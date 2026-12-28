// Run these with `mise run test-web`.

import assert from "node:assert/strict";
import test from "node:test";

import { compileApart } from "./compile_apart.mjs";

const LAYOUT = [{ binding: 0, visibility: 4, buffer: { type: "uniform" } }];

/** A device that writes in `log` when it compiles, with `worker` compiling before it. */
function device(worker, log) {
    class Device {
        features = new Set(["float32-filterable"]);
        limits = { maxBindGroups: 4 };
        createShaderModule() {
            return {};
        }
        createBindGroupLayout() {
            return {};
        }
        createPipelineLayout() {
            return {};
        }
        async createComputePipelineAsync({ compute }) {
            log.push(`page: ${compute.entryPoint}`);
            return "a pipeline";
        }
    }
    compileApart(Device.prototype, worker);
    return new Device();
}

function compile(device) {
    const group = device.createBindGroupLayout({ entries: LAYOUT });
    return device.createComputePipelineAsync({
        layout: device.createPipelineLayout({ bindGroupLayouts: [group, null] }),
        compute: {
            module: device.createShaderModule({ code: "fn main() {}" }),
            entryPoint: "main",
            constants: { a: 1 },
        },
    });
}

test("a pipeline is compiled in the worker first, from the same parts", async () => {
    const log = [];
    const worker = new EventTarget();
    worker.postMessage = ({ port, ...request }) => {
        assert.deepEqual(request, {
            device: {
                requiredFeatures: ["float32-filterable"],
                requiredLimits: { maxBindGroups: 4 },
            },
            groups: [LAYOUT, null],
            code: "fn main() {}",
            entryPoint: "main",
            constants: { a: 1 },
        });
        setTimeout(() => {
            log.push("worker");
            port.postMessage("compiled");
            port.close();
        }, 5);
    };
    assert.equal(await compile(device(worker, log)), "a pipeline");
    assert.deepEqual(log, ["worker", "page: main"]);
});

test("without a worker that runs, the page still compiles", async () => {
    const log = [];
    const worker = new EventTarget();
    worker.postMessage = ({ port }) => port.close();
    const compiling = compile(device(worker, log));
    worker.dispatchEvent(new Event("error"));
    assert.equal(await compiling, "a pipeline");
});
