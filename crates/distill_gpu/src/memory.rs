//! How much memory the graphics card has. wgpu does not say, so this asks the driver, in the way
//! that each kind of driver has for it.
//!
//! This is the only module with unsafe code. wgpu gives out its handle to the driver only
//! through unsafe functions, because a caller could destroy it, or use it after the adapter is
//! gone. Here it is only read from, while the adapter is borrowed.

#![allow(unsafe_code)]

/// The memory of a graphics card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CardMemory {
    /// How many bytes there are for all programs together. If the card shares the computer's
    /// memory, this is the part that it may use.
    pub bytes: u64,
    /// Whether this is the computer's memory, which every program needs, and not the card's own.
    pub is_shared: bool,
}

/// The memory of the graphics card of `adapter`.
///
/// This is `None` if the driver does not say, and always in a browser, which keeps it to itself.
pub fn card_memory(adapter: &wgpu::Adapter) -> Option<CardMemory> {
    let info = adapter.get_info();
    let bytes = match info.backend {
        #[cfg(any(target_os = "linux", windows))]
        wgpu::Backend::Vulkan => vulkan(adapter),
        #[cfg(windows)]
        wgpu::Backend::Dx12 => directx(adapter),
        #[cfg(target_os = "macos")]
        wgpu::Backend::Metal => metal(adapter),
        _ => None,
    };
    bytes.filter(|bytes| *bytes > 0).map(|bytes| CardMemory {
        bytes,
        is_shared: info.device_type != wgpu::DeviceType::DiscreteGpu,
    })
}

#[cfg(any(target_os = "linux", windows))]
fn vulkan(adapter: &wgpu::Adapter) -> Option<u64> {
    // SAFETY: the handle is only read from, and does not outlive `adapter`.
    let adapter = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }?;
    let instance = adapter.shared_instance().raw_instance();
    // SAFETY: the card belongs to this instance, and both exist for as long as `adapter`.
    let memory =
        unsafe { instance.get_physical_device_memory_properties(adapter.raw_physical_device()) };
    // The other heaps are the computer's memory, which is slow for the card. A card can also have
    // a small heap of its own memory that the processor can reach, next to the large one.
    let heaps = memory.memory_heaps_as_slice().iter();
    heaps
        .filter(|heap| heap.flags.contains(ash::vk::MemoryHeapFlags::DEVICE_LOCAL))
        .map(|heap| heap.size)
        .max()
}

#[cfg(windows)]
fn directx(adapter: &wgpu::Adapter) -> Option<u64> {
    // SAFETY: the handle is only read from, and does not outlive `adapter`.
    let adapter = unsafe { adapter.as_hal::<wgpu::hal::api::Dx12>() }?;
    // The default is the memory that is fastest for the card. Its budget is what Windows lets this
    // program use of it.
    let memory = adapter
        .raw_adapter()
        .query_video_memory_info(Default::default());
    Some(memory.ok()?.Budget)
}

#[cfg(target_os = "macos")]
fn metal(adapter: &wgpu::Adapter) -> Option<u64> {
    use objc2_metal::MTLDevice;

    // SAFETY: the handle is only read from, and does not outlive `adapter`.
    let adapter = unsafe { adapter.as_hal::<wgpu::hal::api::Metal>() }?;
    Some(adapter.raw_device().recommendedMaxWorkingSetSize())
}
