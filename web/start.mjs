// Controls what the page shows while the app loads, and if it cannot run. Trunk calls the
// function that this file exports.

const at = (id) => document.getElementById(id);

/** Covers the page with the reason why the app does not run. Only the first reason is shown,
 * because any others are caused by it. */
function stop(title, message) {
    if (at("progress").hidden) return;
    at("title").textContent = title;
    at("message").textContent = message;
    at("progress").hidden = true;
    at("cover").hidden = false;
}

async function checkGpu() {
    if (await navigator.gpu?.requestAdapter()) return;
    stop(
        "This browser gives no access to the GPU",
        "distill needs WebGPU. A recent Chrome or Edge has it. In Brave or Chrome on Linux, turn "
            + "on Vulkan at brave://flags/#enable-vulkan or chrome://flags/#enable-vulkan, then "
            + "restart the browser.",
    );
}

// If the app panics, this ends in a `RuntimeError`. Other errors do not mean that it stopped.
function onError(error) {
    if (error instanceof WebAssembly.RuntimeError) {
        stop("distill stopped", "Something went wrong. Reload the page to start again.");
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
    },
    onSuccess() {
        // Keep the cover if it already says why the app does not run.
        if (!at("progress").hidden) at("cover").hidden = true;
    },
    onFailure() {
        stop("distill could not be loaded", "Check the connection and reload the page.");
    },
});
