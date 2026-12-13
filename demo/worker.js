// Everything happens here, in the visitor's browser: specify-pmi recognises the features,
// step2cam plans them and camlib makes and checks the toolpaths. Nothing is uploaded.
import initSpecify, { IntentEngine } from "./specify/specify_pmi_wasm.js";
import initCam, { process, postSetup, lastPanic } from "./step2cam/step2cam.js";

import { NOT_FEATURES, operationName } from "./report.js";

// demo/build.sh stamps each deploy's URLs with ?v=<hash>; the wasm files carry the same stamp, so a
// cached copy from an earlier deploy is never paired with this one's code.
const stamp = new URL(import.meta.url).search;
const wasm = (path) => ({ module_or_path: new URL(`${path}${stamp}`, import.meta.url) });
const ready = Promise.all([initSpecify(wasm("./specify/specify_pmi_wasm_bg.wasm")), initCam(wasm("./step2cam/step2cam_bg.wasm"))]);
const libraries = new Map();
function loadLibrary(url) {
  if (!libraries.has(url)) {
    libraries.set(url, fetch(url).then((response) => {
      if (!response.ok) throw new Error(`Could not load ${url}: ${response.status} ${response.statusText}`);
      return response.text();
    }).catch((error) => {
      libraries.delete(url); // A failed fetch can be retried on the next plan.
      throw error;
    }));
  }
  return libraries.get(url);
}

let planned = null;
self.onmessage = async ({ data: { id, name, bytes, library, workholding, material, stock, layout, direction, vise, grip, post, setup } }) => {
  if (post) {
    try {
      if (!planned || planned.id !== id) throw new Error("The plan has changed; open the setup again.");
      const program = planned.out.programs.find((p) => p.setup === setup);
      if (!program) throw new Error("The setup has no camlib job.");
      const result = JSON.parse(postSetup(JSON.stringify(program.job), JSON.stringify(planned.tools), planned.machine, setup));
      self.postMessage({ id, post: true, setup, result });
    } catch (error) {
      self.postMessage({ id, post: true, setup, error: String(error?.message ?? error) });
    }
    return;
  }
  planned = null;
  const progress = (event) => {
    if (event.operation) {
      event.label = operationName(event.operation, { id: event.setup }, { setups: Array(event.setups) });
      delete event.operation;
    }
    self.postMessage({ id, progress: event });
  };
  try {
    progress({ stage: "engines" });
    const [, toolsText] = await Promise.all([ready, loadLibrary(library.file)]);
    progress({ stage: "recognising" });
    const tools = JSON.parse(toolsText);
    if (workholding) {
      tools.decisions = [...(tools.decisions || []).filter((d) => d.rule.split("@")[0] !== "setup.workholding"),
        { rule: "setup.workholding", subject: "part", choice: workholding, source: "user", reason: "chosen in the page Workholding block" }];
    }
    if (material) {
      tools.decisions = [...(tools.decisions || []).filter((d) => !(d.rule.split("@")[0] === "requirement.material.group" && d.subject === "part")),
        { rule: "requirement.material.group", subject: "part", choice: material, source: "user", reason: "the stock material entered on the page" }];
    }
    if (layout) {
      tools.decisions = [...(tools.decisions || []).filter((d) => !(d.rule.split("@")[0] === "setup.layout" && d.subject === "part")),
        { rule: "setup.layout", subject: "part", choice: layout, source: "user", reason: "the copies entered on the page" }];
    }
    if (stock) {
      tools.decisions = [...(tools.decisions || []).filter((d) => !(d.rule.split("@")[0] === "setup.standard_sizes" && d.subject === "part")),
        { rule: "setup.standard_sizes", subject: "part", choice: { size_mm: stock }, source: "user", reason: "the stock size entered on the page" }];
    }
    if (direction) {
      tools.decisions = [...(tools.decisions || []).filter((d) => !(d.rule.split("@")[0] === "setup.direction" && d.subject === "part")),
        { rule: "setup.direction", subject: "part", choice: direction, source: "user", reason: "the sides entered on the page" }];
    }
    if (grip) {
      tools.decisions = [...(tools.decisions || []).filter((d) => !(d.rule.split("@")[0] === "machine.clamping" && d.subject === "main")),
        { rule: "machine.clamping", subject: "main", choice: grip, source: "user", reason: "the grip entered on the page" }];
    }
    // The vise entered on the page replaces the machine's own. Only which side its fixed jaw is
    // on is kept: its name, clamping force and parallels belong to the vise that was there.
    if (vise) {
      for (const m of tools.machines || []) {
        const own = (m.workholding || []).find((w) => w.kind === "vise");
        m.workholding = [...(m.workholding || []).filter((w) => w !== own), { kind: "vise", ...(own?.fixed_jaw ? { fixed_jaw: own.fixed_jaw } : {}), ...vise }];
      }
    }
    const input = new Uint8Array(bytes);
    // An assembly opens at its largest part.
    const parts = JSON.parse(IntentEngine.parts(name, input));
    const largest = parts.reduce((a, b) => (b.faces > a.faces ? b : a));
    const notice = parts.length > 1 ? `This file has ${parts.length} parts: showing its largest, ${largest.name}.` : null;
    const engine = IntentEngine.openPart(name, input, largest.part);
    let snapshot;
    try {
      snapshot = JSON.parse(engine.snapshot());
    } finally {
      engine.free();
    }
    const { analysis, mesh } = snapshot;
    progress({ stage: "features", count: analysis.features.filter((f) => !NOT_FEATURES.has(f.family)).length });
    const out = JSON.parse(process(JSON.stringify(analysis), JSON.stringify(mesh), JSON.stringify(tools),
      (event) => progress(JSON.parse(event))));
    planned = { id, out, tools, machine: library.machine };
    self.postMessage({
      id,
      data: { name, notice, analysis, mesh, library, controller_settings: tools.machines?.find((m) => m.id === library.machine)?.controller_settings, tools: tools.tools, rapid_mm_min: tools.rapid_mm_min, gouge_tolerance_mm: tools.gouge_tolerance_mm, ...out },
    });
  } catch (error) {
    // A panic in step2cam traps with no message; it kept the message.
    const panic = error instanceof WebAssembly.RuntimeError ? lastPanic() : null;
    self.postMessage({ id, error: panic ?? String(error?.message ?? error) });
  }
};
