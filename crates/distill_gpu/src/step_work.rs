//! The work that a step does on the GPU, which can be recorded in parts.

use std::ops::Range;

use glam::UVec3;

use crate::{
    BRICK_VOXELS,
    wgpu_helpers::{buffer_group, uniform_buffer},
};

/// Everything that the GPU has to do for a step, ready to be recorded a part at a time.
/// [`StepRunner::work`](crate::StepRunner::work) returns this, and so do the built-in steps.
///
/// Nothing else is drawn while the GPU works on a submission, and a driver stops one that takes
/// several seconds. A large step therefore has to be split over several frames. For this, the work
/// is divided into items, each about as much as a light script does for one brick. Record all the
/// items in order, each once, in as many submissions as needed:
///
/// ```
/// # use distill_gpu::StepWork;
/// fn run(device: &wgpu::Device, queue: &wgpu::Queue, work: &StepWork) {
///     for first in (0..work.items()).step_by(1000) {
///         let mut encoder = device.create_command_encoder(&Default::default());
///         work.record_part(device, &mut encoder, first..first + 1000);
///         queue.submit([encoder.finish()]);
///     }
/// }
/// ```
pub struct StepWork {
    label: &'static str,
    /// The buffers to clear before any of the work.
    clear: Vec<wgpu::Buffer>,
    /// Each dispatch, with the number of its first item.
    dispatches: Vec<(u32, Dispatch)>,
    items: u32,
}

/// One dispatch of a step's work.
pub(crate) struct Dispatch {
    pub(crate) pipeline: wgpu::ComputePipeline,
    /// The bind groups that the pipeline uses, each with its index.
    pub(crate) groups: Vec<(u32, wgpu::BindGroup)>,
    pub(crate) over: Over,
}

/// What a [`Dispatch`] runs over.
pub(crate) enum Over {
    /// This many workgroups, all at once. The second value is the number of items this counts
    /// as.
    Workgroups(UVec3, u32),
    /// The number of workgroups that the GPU has written to this buffer by that time, all at
    /// once. An earlier pass can use this to skip the dispatch. The second value is the number
    /// of items it counts as when it is not skipped.
    Written(wgpu::Buffer, u32),
    /// The bricks given out in the latest round. They can be recorded in parts of any size.
    Bricks(Bricks),
}

/// The bricks that a [`Dispatch`] runs over. Only the GPU knows how many there are.
pub(crate) struct Bricks {
    /// The most bricks there can be.
    pub(crate) most: u32,
    /// The number of items that this many bricks count as.
    pub(crate) items: u32,
    /// Writes the number of workgroups for a part of the bricks into `workgroups`.
    pub(crate) arguments: wgpu::ComputePipeline,
    /// The bind groups that `arguments` uses, except the one at [`PART_GROUP`].
    pub(crate) groups: Vec<(u32, wgpu::BindGroup)>,
    /// The layout of the group at [`PART_GROUP`]: `workgroups`, and the part as a uniform.
    pub(crate) part_layout: wgpu::BindGroupLayout,
    pub(crate) workgroups: wgpu::Buffer,
}

/// The index of the group with which [`Bricks::arguments`] is told which part it is for.
const PART_GROUP: u32 = 2;

/// The number of bricks in each dispatch of [`Over::batches`]. The passes that use it must have
/// this as their `@workgroup_size`.
const BATCH: u32 = 2048;
const BATCH_WORKGROUP_SIZE: u32 = 64;

impl Over {
    /// Splits a pass over `bricks` into several dispatches, each given with the number of its
    /// first brick. The pass has one invocation for each brick, which takes as long as `items`
    /// items.
    pub(crate) fn batches(bricks: u32, items: u32) -> impl Iterator<Item = (u32, Self)> {
        (0..bricks).step_by(BATCH as usize).map(move |first| {
            let some = BATCH.min(bricks - first);
            let groups = UVec3::new(some.div_ceil(BATCH_WORKGROUP_SIZE), 1, 1);
            (first, Self::Workgroups(groups, some * items))
        })
    }

    /// Enough workgroups to cover `n` points, with `size` invocations along each side of a
    /// workgroup.
    pub(crate) fn grid(size: u32, n: UVec3) -> Self {
        let groups = n.map(|n| n.div_ceil(size));
        let invocations = groups.as_u64vec3().element_product() * u64::from(size.pow(3));
        let items = invocations.div_ceil(u64::from(BRICK_VOXELS)) as u32;
        Self::Workgroups(groups, items)
    }

    /// A single workgroup.
    pub(crate) fn once() -> Self {
        Self::Workgroups(UVec3::ONE, 1)
    }

    pub(crate) fn items(&self) -> u32 {
        match self {
            Self::Workgroups(_, items) | Self::Written(_, items) => *items,
            Self::Bricks(bricks) => bricks.items,
        }
    }
}

impl StepWork {
    pub(crate) fn new(
        label: &'static str,
        clear: Vec<wgpu::Buffer>,
        dispatches: Vec<Dispatch>,
    ) -> Self {
        let mut items = 0;
        let dispatches = dispatches
            .into_iter()
            .map(|dispatch| {
                let first = items;
                items += dispatch.over.items();
                (first, dispatch)
            })
            .collect();
        Self {
            label,
            clear,
            dispatches,
            items,
        }
    }

    /// How many items the work is divided into.
    pub fn items(&self) -> u32 {
        self.items
    }

    /// Records the items in `part` into `encoder`. Some of the work cannot be split. It is recorded
    /// with its first item, so a part can take longer than its number of items suggests.
    pub fn record_part(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        part: Range<u32>,
    ) {
        if part.start == 0 {
            for buffer in &self.clear {
                encoder.clear_buffer(buffer, 0, None);
            }
        }
        // This is a single pass, because wgpu gives each pass its own command buffers, which take
        // about 100 KB of GPU memory and are never freed.
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(self.label),
            timestamp_writes: None,
        });
        for (first, dispatch) in &self.dispatches {
            let end = first + dispatch.over.items();
            let part = part.start.max(*first)..part.end.min(end);
            if !part.is_empty() {
                dispatch.record(device, &mut pass, part.start - first..part.end - first);
            }
        }
    }
}

impl Dispatch {
    /// Records the items in `part` into `pass`.
    fn record(&self, device: &wgpu::Device, pass: &mut wgpu::ComputePass, part: Range<u32>) {
        match &self.over {
            Over::Workgroups(groups, _) => {
                if part.start == 0 {
                    set(pass, &self.pipeline, &self.groups);
                    pass.dispatch_workgroups(groups.x, groups.y, groups.z);
                }
            }
            Over::Written(workgroups, _) => {
                if part.start == 0 {
                    set(pass, &self.pipeline, &self.groups);
                    pass.dispatch_workgroups_indirect(workgroups, 0);
                }
            }
            Over::Bricks(bricks) => {
                bricks.size(device, pass, part);
                set(pass, &self.pipeline, &self.groups);
                pass.dispatch_workgroups_indirect(&bricks.workgroups, 0);
            }
        }
    }
}

impl Bricks {
    /// Records a pass that writes the number of workgroups for the bricks in `part`, which
    /// counts items.
    fn size(&self, device: &wgpu::Device, pass: &mut wgpu::ComputePass, part: Range<u32>) {
        let [start, end] = [part.start, part.end].map(|item| {
            let bricks = u64::from(item) * u64::from(self.most);
            bricks.div_ceil(u64::from(self.items)) as u32
        });
        let part = uniform_buffer(device, "distill step part", &[start, end, 0, 0]);
        let part = buffer_group(
            device,
            "distill step part",
            &self.part_layout,
            &[(0, &self.workgroups), (2, &part)],
        );
        set(pass, &self.arguments, &self.groups);
        pass.set_bind_group(PART_GROUP, &part, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
}

/// Sets `pipeline` and the bind groups that it uses.
fn set(
    pass: &mut wgpu::ComputePass,
    pipeline: &wgpu::ComputePipeline,
    groups: &[(u32, wgpu::BindGroup)],
) {
    pass.set_pipeline(pipeline);
    for (index, group) in groups {
        pass.set_bind_group(*index, group, &[]);
    }
}
