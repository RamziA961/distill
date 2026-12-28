//! Has a browser compile pipelines in the background.
//!
//! Browsers have a function for this, `createComputePipelineAsync`, but wgpu only calls the other
//! one, `createComputePipeline`. For a short time, this puts a function of its own in the place of
//! that one. The pipelines are then made twice. The first time, the browser is only asked to start
//! compiling what wgpu asks for. Once all of it is ready, wgpu asks again, and gets that.

use std::{cell::RefCell, collections::VecDeque, rc::Rc};

use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use wgpu::webgpu::GpuDevice;

/// The function that wgpu calls to make a pipeline.
const CREATE: &str = "createComputePipeline";

/// See [`super::compile`].
pub(super) async fn compile<T>(device: &wgpu::Device, make: impl Fn() -> T) -> T {
    let device = device
        .as_webgpu()
        .expect("a browser gives out no other device");
    let started = Rc::new(RefCell::new(Vec::new()));
    let start = {
        let (device, started) = (device.clone(), started.clone());
        move |descriptor: JsValue| {
            let pipeline = device.create_compute_pipeline_async(descriptor.unchecked_ref());
            started.borrow_mut().push(JsFuture::from(pipeline));
            // wgpu only keeps this, and what it keeps is dropped below.
            JsValue::UNDEFINED
        }
    };
    drop(with_create(device, start, &make));

    let mut compiled = VecDeque::new();
    for pipeline in started.take() {
        match pipeline.await {
            Ok(pipeline) => compiled.push_back(JsValue::from(pipeline)),
            // The browser refuses this pipeline. Let wgpu ask for it as usual, to find out why.
            Err(_) => return make(),
        }
    }
    let take = move |_| {
        (compiled.pop_front()).expect("the same pipelines are made each time, in the same order")
    };
    with_create(device, take, &make)
}

/// What `make` makes while `create` answers wgpu's calls to [`CREATE`].
fn with_create<T>(
    device: &GpuDevice,
    create: impl FnMut(JsValue) -> JsValue + 'static,
    make: impl Fn() -> T,
) -> T {
    const OPEN: &str = "a device can be given properties";
    let create = Closure::<dyn FnMut(JsValue) -> JsValue>::new(create);
    // The browser's own function belongs to the class of the device. One on the device itself goes
    // before it, and the browser's is back once that is deleted.
    js_sys::Reflect::set(device, &CREATE.into(), create.as_ref()).expect(OPEN);
    let made = make();
    js_sys::Reflect::delete_property(device.unchecked_ref::<js_sys::Object>(), &CREATE.into())
        .expect(OPEN);
    made
}
