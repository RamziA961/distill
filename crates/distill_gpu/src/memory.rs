//! How much memory the graphics card has, and how much is in use. wgpu does not say, so this asks
//! the driver, in the way that each kind of driver has for it.
//!
//! This is the only module with unsafe code. wgpu gives out its handle to the driver only
//! through unsafe functions, because a caller could destroy it, or use it after the adapter is
//! gone. Here it is only read from, while the adapter is borrowed.

/// The memory of a graphics card, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CardMemory {
    /// How much there is for all programs together. If the card shares the computer's memory,
    /// this is the part that it may use.
    pub total: u64,
    /// Whether this is the computer's memory, which every program needs, and not the card's own.
    pub is_shared: bool,
    /// How much this program uses, if the driver says so.
    pub used_here: Option<u64>,
    /// About how much all other programs use, if the driver says so.
    pub used_elsewhere: Option<u64>,
}

/// The memory of the graphics card of `adapter`, as it is now.
///
/// This is `None` if the driver does not say, and always in a browser, which keeps it to itself.
pub fn card_memory(adapter: &wgpu::Adapter) -> Option<CardMemory> {
    let info = adapter.get_info();
    let answer: Option<Answer> = match info.backend {
        #[cfg(any(target_os = "linux", windows))]
        wgpu::Backend::Vulkan => vulkan(adapter),
        #[cfg(windows)]
        wgpu::Backend::Dx12 => directx(adapter),
        #[cfg(target_os = "macos")]
        wgpu::Backend::Metal => metal(adapter),
        _ => None,
    };
    let Answer {
        total,
        used_here,
        budget,
    } = answer.filter(|answer| answer.total > 0)?;
    // Without a graphics card, a driver can use the processor instead. It then has no memory of its
    // own to count, and what it says is in use leaves out large blocks.
    let is_card = info.device_type != wgpu::DeviceType::Cpu;
    Some(CardMemory {
        total,
        is_shared: info.device_type != wgpu::DeviceType::DiscreteGpu,
        used_here: used_here.filter(|_| is_card),
        used_elsewhere: (budget.filter(|_| is_card)).map(|budget| total.saturating_sub(budget)),
    })
}

/// What a driver says, in bytes.
struct Answer {
    total: u64,
    /// How much this program uses.
    used_here: Option<u64>,
    /// How much this program could use in all, given what others use now.
    budget: Option<u64>,
}

#[cfg(any(target_os = "linux", windows))]
fn vulkan(adapter: &wgpu::Adapter) -> Option<Answer> {
    use ash::{ext::memory_budget, vk};

    // SAFETY: the handle is only read from, and does not outlive `adapter`.
    let adapter = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }?;
    let (card, about) = (
        adapter.raw_physical_device(),
        adapter.physical_device_capabilities(),
    );
    let shared = adapter.shared_instance();
    let instance = shared.raw_instance();
    // The question about use came with version 1.1, and needs an extension.
    let says_use = shared.instance_api_version() >= vk::API_VERSION_1_1
        && about.properties().api_version >= vk::API_VERSION_1_1
        && supports(instance, card, memory_budget::NAME);
    let mut use_now = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
    let memory = if says_use {
        let mut memory = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut use_now);
        // SAFETY: the card belongs to this instance, and both exist for as long as `adapter`. They
        // have the version and the extension that this needs.
        unsafe { instance.get_physical_device_memory_properties2(card, &mut memory) };
        memory.memory_properties
    } else {
        // SAFETY: the card belongs to this instance, and both exist for as long as `adapter`.
        unsafe { instance.get_physical_device_memory_properties(card) }
    };
    // The other heaps are the computer's memory, which is slow for the card. A card can also have
    // a small heap of its own memory that the processor can reach, next to the large one.
    let heaps = memory.memory_heaps_as_slice().iter().enumerate();
    let (index, heap) = heaps
        .filter(|(_, heap)| heap.flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
        .max_by_key(|(_, heap)| heap.size)?;
    Some(Answer {
        total: heap.size,
        used_here: says_use.then(|| use_now.heap_usage[index]),
        budget: says_use.then(|| use_now.heap_budget[index]),
    })
}

/// Whether the driver of `card` has `extension`. wgpu has a list of these too, but leaves out the one
/// about memory for some AMD drivers. They could count too much, and wgpu then refused to allocate
/// anything. Here the count is only shown.
#[cfg(any(target_os = "linux", windows))]
fn supports(
    instance: &ash::Instance,
    card: ash::vk::PhysicalDevice,
    extension: &std::ffi::CStr,
) -> bool {
    // SAFETY: the only caller has a card that belongs to this instance, and both exist.
    let extensions = unsafe { instance.enumerate_device_extension_properties(card) };
    extensions.is_ok_and(|extensions| {
        (extensions.iter()).any(|one| one.extension_name_as_c_str() == Ok(extension))
    })
}

#[cfg(windows)]
fn directx(adapter: &wgpu::Adapter) -> Option<Answer> {
    // SAFETY: the handle is only read from, and does not outlive `adapter`.
    let adapter = unsafe { adapter.as_hal::<wgpu::hal::api::Dx12>() }?;
    let adapter = adapter.raw_adapter();
    // The default is the memory that is fastest for the card.
    let memory = adapter.query_video_memory_info(Default::default()).ok()?;
    // SAFETY: this only reads from the adapter, which exists.
    let about = unsafe { adapter.GetDesc() }.ok()?;
    Some(Answer {
        // A card that shares the computer's memory has little or none of its own.
        total: (about.DedicatedVideoMemory as u64).max(memory.Budget),
        used_here: Some(memory.CurrentUsage),
        budget: Some(memory.Budget),
    })
}

#[cfg(target_os = "macos")]
fn metal(adapter: &wgpu::Adapter) -> Option<Answer> {
    use objc2_metal::MTLDevice;

    // SAFETY: the handle is only read from, and does not outlive `adapter`.
    let adapter = unsafe { adapter.as_hal::<wgpu::hal::api::Metal>() }?;
    let device = adapter.raw_device();
    Some(Answer {
        total: device.recommendedMaxWorkingSetSize(),
        used_here: Some(device.currentAllocatedSize() as u64),
        // Metal does not say what other programs use.
        budget: None,
    })
}
