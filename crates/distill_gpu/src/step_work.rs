//! A step's work on the GPU, which can be recorded a part at a time.

use std::ops::Range;

use glam::UVec3;

use crate::{
    BRICK_VOXELS,
    wgpu_helpers::{buffer_group, uniform_buffer},
};

/// All a step does on the GPU, in order: what [`crate::StepRunner`] and
/// [`crate::TrueDistances`] plan.
///
/// Its items, each at most about the work a light script is at a brick's voxels, can be
/// recorded in several submissions, in order and each once. Nothing else is drawn while a
/// submission runs, and a driver stops one that takes seconds, so a step as heavy as its
/// grid and script make it must not have to be one.
pub struct StepWork {
    label: &'static str,
    /// Buffers to clear before any of it.
    clear: Vec<wgpu::Buffer>,
    /// Each dispatch, after the first of its items.
    dispatches: Vec<(u32, Dispatch)>,
    items: u32,
}

/// A dispatch of a step's work.
pub(crate) struct Dispatch {
    pub(crate) pipeline: wgpu::ComputePipeline,
    /// The groups its pipeline binds, each at its index.
    pub(crate) groups: Vec<(u32, wgpu::BindGroup)>,
    pub(crate) over: Over,
}

/// What a [`Dispatch`] goes over.
pub(crate) enum Over {
    /// This many workgroups, all at once, as so many items.
    Workgroups(UVec3, u32),
    /// The number of workgroups that the GPU has written to this buffer by then, all at once. An
    /// earlier pass can so skip this one. The items are for when it is not skipped.
    Written(wgpu::Buffer, u32),
    /// The bricks of the latest round given, any part of them at a time.
    Bricks(Bricks),
}

/// The bricks a [`Dispatch`] goes over. Only the GPU knows how many there are.
pub(crate) struct Bricks {
    /// The most there can be.
    pub(crate) most: u32,
    /// The items going over that many is.
    pub(crate) items: u32,
    /// Writes the workgroups for a part of them into `workgroups`.
    pub(crate) arguments: wgpu::ComputePipeline,
    /// The groups `arguments` binds, but for the one at [`PART_GROUP`].
    pub(crate) groups: Vec<(u32, wgpu::BindGroup)>,
    /// The layout of that one: `workgroups`, and the part as a uniform.
    pub(crate) part_layout: wgpu::BindGroupLayout,
    pub(crate) workgroups: wgpu::Buffer,
}

/// Where [`Bricks::arguments`] binds the part it is for.
const PART_GROUP: u32 = 2;

/// How many bricks each dispatch of [`Over::batches`] goes over, and the `@workgroup_size` that its
/// passes must have.
const BATCH: u32 = 2048;
const BATCH_WORKGROUP_SIZE: u32 = 64;

impl Over {
    /// Splits a pass over `bricks` into several dispatches, each with the first brick it is for. The
    /// pass has one invocation a brick, which takes as long as `items` items.
    pub(crate) fn batches(bricks: u32, items: u32) -> impl Iterator<Item = (u32, Self)> {
        (0..bricks).step_by(BATCH as usize).map(move |first| {
            let some = BATCH.min(bricks - first);
            let groups = UVec3::new(some.div_ceil(BATCH_WORKGROUP_SIZE), 1, 1);
            (first, Self::Workgroups(groups, some * items))
        })
    }

    /// The workgroups `size` invocations a side that cover `n`.
    pub(crate) fn grid(size: u32, n: UVec3) -> Self {
        let groups = n.map(|n| n.div_ceil(size));
        let invocations = groups.as_u64vec3().element_product() * u64::from(size.pow(3));
        let items = invocations.div_ceil(u64::from(BRICK_VOXELS)) as u32;
        Self::Workgroups(groups, items)
    }

    /// One workgroup.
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

    /// How many items it has.
    pub fn items(&self) -> u32 {
        self.items
    }

    /// Records `part` of its items, in one pass, as wgpu gives each pass command buffers of
    /// its own, about 100 KB of GPU memory each, and never frees them. A dispatch that goes
    /// all at once is recorded with the first of its items.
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
    /// Records `part` of its items into `pass`.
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
    /// Records writing the workgroups that go over the bricks of `part`, in items.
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

/// Sets `pipeline` and the groups it binds.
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
