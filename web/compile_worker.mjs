// The worker that `compile_apart.mjs` uses. It compiles each pipeline that it is sent, only so that
// the browser has it ready when the page asks for the same one.

let device;

async function open(descriptor) {
    const adapter = await navigator.gpu.requestAdapter({
        powerPreference: "high-performance",
    });
    return adapter.requestDevice(descriptor);
}

async function compile({ device: descriptor, groups, code, entryPoint, constants }) {
    device ??= open(descriptor);
    const gpu = await device;
    const bindGroupLayouts = groups.map((entries) =>
        entries && gpu.createBindGroupLayout({ entries })
    );
    return gpu.createComputePipelineAsync({
        layout: gpu.createPipelineLayout({ bindGroupLayouts }),
        compute: { module: gpu.createShaderModule({ code }), entryPoint, constants },
    });
}

// The pipelines that the page has not made yet.
const kept = new Set();

globalThis.onmessage = async ({ data }) => {
    // If this fails, the page finds out why when it compiles the pipeline itself.
    const pipeline = await compile(data).catch(() => null);
    kept.add(pipeline);
    data.port.onmessage = () => kept.delete(pipeline);
    data.port.postMessage("compiled");
};
