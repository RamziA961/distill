// Controls what the page shows while the app loads, and if it cannot run. Trunk calls the
// function that this file exports.

import { compileApart } from "./compile_apart.mjs";

const at = (id) => document.getElementById(id);

// The stages of the start, in order, with what the page says at each. The cover has the current one
// as its `data-stage`, which decides what the page shows of it.
const STAGES = {
    downloading: "Downloading distill…",
    starting: "Starting…",
    preparing: "Preparing the graphics…",
    drawing: "Drawing the first picture…",
    // The app is on the page, without the cover.
    drawn: "",
};

/** Moves on to `stage`. The app calls this too, so the page can hear of an earlier stage after a
 * later one, and ignores it. */
function reach(stage) {
    const { dataset } = at("cover");
    const order = Object.keys(STAGES);
    if (
        dataset.stage === "stopped"
        || order.indexOf(stage) <= order.indexOf(dataset.stage)
    ) return;
    dataset.stage = stage;
    at("message").textContent = STAGES[stage];
}
globalThis.distillReached = reach;

/** Covers the page with the reason why the app does not run. Only the first reason is shown,
 * because any others are caused by it. */
function stop(title, message, details = "") {
    const { dataset } = at("cover");
    if (dataset.stage === "stopped") return;
    dataset.stage = "stopped";
    at("title").textContent = title;
    at("message").textContent = message;
    at("details").textContent = details;
}

// What the GPU has to be able to do: read a texture of whole floats smoothly, which is how the app
// draws the model. The app asks for it as `SDF_FEATURE`.
const NEEDED = "float32-filterable";

/** Why the app cannot run in the browser that `navigator` describes, as a title and what to do
 * about it, or `undefined` if it can. */
export async function problem(navigator, isSecure) {
    // Browsers hide WebGPU from pages that others could have changed on the way.
    if (!isSecure) {
        return [
            "distill needs a secure address",
            "Browsers only let secure pages use the graphics chip. Open this page with https:// at the "
            + "start of its address.",
        ];
    }
    // A browser can also fail to answer, such as when its GPU process has crashed.
    const adapter = await navigator.gpu?.requestAdapter().catch(() => null);
    if (!adapter) {
        return ["distill cannot run in this browser", howToGetWebGpu(navigator)];
    }
    if (!adapter.features.has(NEEDED)) {
        return [
            "distill cannot run on this device",
            `Its graphics chip lacks a feature that distill needs to draw models (${NEEDED}). `
            + "Try a newer device or a computer.",
        ];
    }
}

/** What the user can do to get WebGPU in this browser. */
function howToGetWebGpu({ userAgent, maxTouchPoints, brave }) {
    const is = (name) => userAgent.includes(name);
    // An iPad says that it is a Mac, but no Mac has a touch screen.
    if (is("iPhone") || is("iPad") || (is("Macintosh") && maxTouchPoints > 1)) {
        return "distill needs WebGPU, which comes with iPadOS 26 and iOS 26. To update, open "
            + "Settings, then General, then Software Update. Another browser will not help.";
    }
    if (is("Android")) {
        return "distill needs WebGPU. Try the latest version of Chrome, on Android 12 or later. "
            + "Some devices do not support it yet.";
    }
    if (is("Linux") && is("Chrome")) {
        const flags = brave ? "brave://flags" : "chrome://flags";
        return "distill needs WebGPU, which uses Vulkan on Linux. Turn on Vulkan at "
            + `${flags}/#enable-vulkan, then restart the browser.`;
    }
    if (is("Linux")) {
        return "distill needs WebGPU. Try the latest version of Chrome or Brave. If distill does "
            + "not start there either, turn on Vulkan at chrome://flags/#enable-vulkan.";
    }
    if (is("Macintosh") && !is("Chrome") && !is("Firefox")) {
        return "distill needs WebGPU, which comes with Safari 26. Update macOS, or try the latest "
            + "version of Chrome or Edge.";
    }
    return "distill needs WebGPU. Update your browser, or try the latest version of Chrome or Edge. "
        + "If that does not help, turn on graphics acceleration in the browser's settings.";
}

async function checkGpu() {
    const found = await problem(navigator, isSecureContext);
    if (found) return stop(...found);
    // Every browser on an iPad or iPhone is Safari inside, and says that Apple made it.
    if (navigator.vendor.startsWith("Apple")) {
        compileApart(
            GPUDevice.prototype,
            new Worker("compile_worker.mjs", { type: "module" }),
        );
    }
}

const RESTORE =
    "Reload the page to start again. Any unsaved changes are in the Restore menu, except for "
    + "those from the last few seconds.";

/** The app calls this when the GPU reports an error, after which it no longer draws. `details` is
 * the GPU's own description, for a report of the problem. */
globalThis.distillStopped = (isFull, details) => {
    const title = isFull ? "The graphics chip ran out of memory" : "distill stopped";
    const why = isFull
        ? "Close other pages and apps, or use a smaller model. "
        : "The graphics chip reported the problem below. ";
    stop(title, why + RESTORE, details);
};

// If the app panics, this ends in a `RuntimeError`. Other errors do not mean that it stopped.
function onError(error) {
    if (error instanceof WebAssembly.RuntimeError) {
        stop("distill stopped", RESTORE);
    }
}
addEventListener("error", (event) => onError(event.error));
addEventListener("unhandledrejection", (event) => onError(event.reason));

export default () => ({
    onStart: checkGpu,
    onProgress({ current, total }) {
        // If the server compresses the app, `total` is the compressed size, but `current` is
        // always the uncompressed one.
        const size = Number(at("progress").dataset.size) || total;
        if (size) at("progress").value = current / size;
        if (size && current >= size) reach("starting");
    },
    // The size can be unknown or wrong, so this may be the first sign that the app is loaded.
    onSuccess: () => reach("starting"),
    onFailure() {
        stop(
            "distill could not be loaded",
            "Check your internet connection, then reload the page.",
        );
    },
});
