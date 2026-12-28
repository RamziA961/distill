// Keeps Safari drawing while it compiles shaders.
//
// `createComputePipelineAsync` should compile in the background, and in other browsers it does. In
// Safari, the page draws nothing until it is done. A worker with a GPU device of its own does not
// hold up the page, and once it has compiled a shader, Safari has it ready for the page too. Each
// pipeline is therefore compiled in a worker before the page asks for it.

/** What each shader module and layout was made from, because a worker cannot be given the objects
 * themselves. */
const madeFrom = new WeakMap();

/** Makes `name`, a function of `Device` that makes an object, remember `describe(descriptor)`. */
function remember(Device, name, describe) {
    const create = Device[name];
    Device[name] = function(descriptor) {
        const object = create.call(this, descriptor);
        madeFrom.set(object, describe(descriptor));
        return object;
    };
}

/** Makes `Device`, the prototype of `GPUDevice`, compile in `worker` first. */
export function compileApart(Device, worker) {
    remember(Device, "createShaderModule", ({ code }) => code);
    remember(Device, "createBindGroupLayout", ({ entries }) => entries);
    remember(
        Device,
        "createPipelineLayout",
        ({ bindGroupLayouts }) =>
            bindGroupLayouts.map((group) => group && madeFrom.get(group)),
    );

    // If the worker cannot run, the page compiles as usual.
    const broken = new Promise((resolve) => worker.addEventListener("error", resolve));
    const compile = Device.createComputePipelineAsync;
    Device.createComputePipelineAsync = async function(descriptor) {
        const { module, entryPoint, constants } = descriptor.compute;
        const { port1: port, port2: theirs } = new MessageChannel();
        const compiled = new Promise((resolve) => port.onmessage = resolve);
        const limits = {};
        for (const name in this.limits) limits[name] = this.limits[name];
        const request = {
            device: { requiredFeatures: [...this.features], requiredLimits: limits },
            groups: madeFrom.get(descriptor.layout),
            code: madeFrom.get(module),
            entryPoint,
            constants,
            port: theirs,
        };
        worker.postMessage(request, [theirs]);
        await Promise.race([compiled, broken]);
        try {
            return await compile.call(this, descriptor);
        } finally {
            // The worker can let go of its own pipeline now.
            port.postMessage("made");
            port.close();
        }
    };
}
