// Tests what the page says while the app starts, and if it cannot run. `mise run test-web` runs this.

import assert from "node:assert/strict";
import { test } from "node:test";

// The page's script listens for errors as soon as it is loaded.
globalThis.addEventListener = () => {};
// The parts of the page that the script changes.
const page = {};
globalThis.document = { getElementById: (id) => page[id] };
const { default: start, problem } = await import("./start.mjs");

const SAFARI = "AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.6 Safari/605.1.15";
const CHROME = "AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36";
const MAC = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)";

/** A browser whose GPU has these features, or that gives no access to one. */
function browser(userAgent, features, more = {}) {
    const adapter = features && { features: new Set(features) };
    const gpu = { requestAdapter: async () => adapter ?? null };
    return { userAgent, maxTouchPoints: 0, gpu, ...more };
}

test("nothing is said if the app can run", async () => {
    const able = browser(`${MAC} ${CHROME}`, ["float32-filterable"]);
    assert.equal(await problem(able, true), undefined);
});

test("the advice without WebGPU suits the device and the browser", async () => {
    const linux = `Mozilla/5.0 (X11; Linux x86_64) ${CHROME}`;
    const cases = [
        [`${MAC} ${SAFARI}`, { maxTouchPoints: 5 }, /iPadOS/],
        [`Mozilla/5.0 (iPhone; CPU iPhone OS 18_6 like Mac OS X) ${SAFARI}`, {}, /iOS/],
        [`${MAC} ${SAFARI}`, {}, /comes with Safari 26/],
        [`${MAC} ${CHROME}`, {}, /Update your browser/],
        [`Mozilla/5.0 (Linux; Android 11; K) ${CHROME}`, {}, /Android 12/],
        [linux, {}, /at chrome:\/\/flags/],
        [linux, { brave: {} }, /at brave:\/\/flags/],
        [
            "Mozilla/5.0 (X11; Linux x86_64; rv:150.0) Gecko/20100101 Firefox/150.0",
            {},
            /Chrome or Brave/,
        ],
        [`Mozilla/5.0 (Windows NT 10.0; Win64; x64) ${CHROME}`, {}, /acceleration/],
    ];
    for (const [userAgent, more, advice] of cases) {
        const [title, message] = await problem(browser(userAgent, undefined, more), true);
        assert.match(title, /in this browser/);
        assert.match(message, advice, userAgent);
    }
});

test("a browser that has no WebGPU at all, or fails to answer, is the same as one without a GPU", async () => {
    const fails = {
        requestAdapter: () => Promise.reject(new Error("the GPU process is gone")),
    };
    for (const gpu of [undefined, fails]) {
        const [title] = await problem(browser(`${MAC} ${CHROME}`, [], { gpu }), true);
        assert.match(title, /in this browser/);
    }
});

test("a GPU that cannot draw the model is named as the reason", async () => {
    const [title, message] = await problem(
        browser(`${MAC} ${SAFARI}`, ["shader-f16"]),
        true,
    );
    assert.match(title, /on this device/);
    assert.match(message, /float32-filterable/);
});

test("an address that is not secure is named as the reason", async () => {
    const [title] = await problem(
        browser(`${MAC} ${CHROME}`, undefined, { gpu: undefined }),
        false,
    );
    assert.match(title, /secure address/);
});

/** Puts the page back to how it is before anything is loaded. */
function reload() {
    for (const id of ["title", "message", "details"]) page[id] = { textContent: "" };
    page.cover = { dataset: { stage: "downloading" } };
    page.progress = { value: 0, dataset: { size: "100" } };
}

test("the start only moves forward", () => {
    reload();
    const { onProgress, onSuccess } = start();
    onProgress({ current: 50, total: 20 });
    assert.equal(page.progress.value, 0.5);
    assert.equal(page.cover.dataset.stage, "downloading");
    onProgress({ current: 100, total: 20 });
    assert.equal(page.cover.dataset.stage, "starting");
    distillReached("preparing");
    onSuccess();
    assert.match(page.message.textContent, /Preparing/);
    distillReached("drawn");
    distillReached("drawing");
    assert.equal(page.cover.dataset.stage, "drawn");
});

test("once the app has stopped, the first reason stays", () => {
    reload();
    distillReached("drawn");
    distillStopped(true, "out of memory");
    distillStopped(false, "another");
    distillReached("drawn");
    start().onFailure();
    assert.equal(page.cover.dataset.stage, "stopped");
    assert.match(page.title.textContent, /ran out of memory/);
    assert.equal(page.details.textContent, "out of memory");
});
