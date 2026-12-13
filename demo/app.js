// The step2cam demo page. Draws what worker.js returns: features on the left in
// three-cad-viewer, camlib's toolpaths on the right in three.js, both in model coordinates and
// a shared camera in top setups, with features, operations, toolpaths and camlib's moves linked to each other.

import * as THREE from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { LineMaterial } from "three/addons/lines/LineMaterial.js";
import { LineSegments2 } from "three/addons/lines/LineSegments2.js";
import { LineSegmentsGeometry } from "three/addons/lines/LineSegmentsGeometry.js";
import { Display, Viewer } from "three-cad-viewer";
import { createStock } from "./stock.js";
import { NOT_FEATURES, reportDocument, trim, featureName, operationName, describeTime, escapeHtml, STAGES, describeSource, planWarnings, warningText, checkText, workholdingText, setupZero, warningOperations, toolChoiceRows } from "./report.js";

const $ = (id) => document.getElementById(id);
const FACING = "#a6b0be", ROUGHING = "#fb923c", RAPID = "#59626f", BODY = "#8d97a6", UNPLANNED = "#6b7482";
const PALETTE = ["#2dd4bf", "#5aa9ff", "#ffb020", "#f472b6", "#a78bfa", "#a3e635", "#fb7185", "#38bdf8"];
const ROUGHED = "#7fb7a8", NOT_CUT = "#ff7a4d";
const PLAYBACK_SECONDS = 45;
const ROW_HEIGHT = 20;

let model = null;        // the current part, see buildModel
let focusKey = null;     // what is hovered: a feature id or an operation id
let pinKey = null;       // what was clicked
// Counts an event with GoatCounter (index.html): only that it happened, never anything about the
// file. The counter loads after the page starts (and not at all if blocked): an early count waits up
// to 15 s for it.
function count(event, tries = 30) {
  try {
    if (window.goatcounter?.count) return window.goatcounter.count({ path: event, title: event, event: true });
  } catch { return; /* not counted */ }
  if (tries > 0) setTimeout(() => count(event, tries - 1), 500);
}
// The same event counted at most once per page load (a tab opened, a Why read).
const countedOnce = new Set();
function countOnce(event) {
  if (!countedOnce.has(event)) { countedOnce.add(event); count(event); }
}
// n in broad groups: band(4, [2, 3, 6], 1) is "3–5".
function band(n, edges, from = 0) {
  for (const [i, e] of edges.entries()) {
    if (n < e) {
      const lo = i ? edges[i - 1] : from;
      return e - lo === 1 ? String(lo) : `${lo}–${e - 1}`;
    }
  }
  return `${edges.at(-1)}+`;
}
const DAY_BANDS = [2, 3, 4, 6, 11, 21, 51];
// Whether people come back: once a day, on opening, how many different days this browser has used
// step2cam and how long since its first, in broad groups. The tally stays in the browser; no id is
// sent, so nothing links one browser's counts together.
const USE_DAYS = "step2cam.use-days"; // { first, last, days }
function useDays() {
  try { return JSON.parse(localStorage.getItem(USE_DAYS) || "null")?.days ?? 1; } catch { return 1; }
}
function countReturn() {
  try {
    const today = new Date().toLocaleDateString("en-CA"); // YYYY-MM-DD, local
    const was = JSON.parse(localStorage.getItem(USE_DAYS) || "null");
    if (was?.last === today) return;
    const use = { first: was?.first ?? today, last: today, days: (was?.days ?? 0) + 1 };
    localStorage.setItem(USE_DAYS, JSON.stringify(use));
    const since = Math.round((Date.parse(today) - Date.parse(use.first)) / 864e5);
    count(`use: day ${band(use.days, DAY_BANDS, 1)}`);
    count(`use: first ${since === 0 ? "today" : since < 7 ? "1–6 days ago" : since < 28 ? "1–4 weeks ago" : since < 91 ? "1–3 months ago" : "3+ months ago"}`);
  } catch { /* not counted */ }
}
// What happened to a visitor's own STEP file: planned (and on which of their files and days of use,
// to see whether people come back with another), camlib could not run the plan, or the file failed
// with a short reason. Never the file's name or contents.
const OWN_FILES = "step2cam.own-files";
function countOwnFile(data, error) {
  try {
    if (error) return count(`own-file failed: ${shortReason(String(error).replaceAll(openPart.name, "the file"))}`);
    const n = +(localStorage.getItem(OWN_FILES) || 0) + 1;
    localStorage.setItem(OWN_FILES, n);
    count(data.error ? "own-file: camlib could not run the plan" : "own-file: planned");
    count(`own-file: file ${band(n, [2, 3, 4, 6, 11], 1)}, day ${band(useDays(), DAY_BANDS, 1)}`);
  } catch { /* not counted */ }
}
// An error short enough to count together: its last line, without paths, numbers as N.
function shortReason(error) {
  const last = String(error?.message ?? error).trim().split("\n").at(-1) || "unknown";
  return last.replace(/^(Uncaught )?(\w*Error): /, "").replace(/(\/[\w.-]+)+/g, "…")
    .replace(/\d+(\.\d+)?/g, "N").slice(0, 80) || "unknown";
}

let time = 0;            // playhead, in estimated machining seconds
let playing = false;
let showRapids = false;  // moves through the air in the toolpath view
let showCurrent = true;  // while playing, the operation being cut stands out
let showStock = true;    // the block, cut away as the program plays
let paintedLayer = null; // the depth layer last painted bold
let paintedOp = null;    // the operation the toolpath view was last painted for
let hoveredLine = null;  // the move under the pointer

// ------------------------------------------------------------------------------------------
// The data: operations, features and camlib's moves
// ------------------------------------------------------------------------------------------

function buildModel(data) {
  const operations = new Map(), features = new Map();
  for (const f of data.analysis.features) {
    if (!NOT_FEATURES.has(f.family)) features.set(f.id, { ...f, operations: [], color: UNPLANNED, name: featureName(f) });
  }
  let next = 0;
  for (const setup of data.plan.setups) {
    setup.operations.forEach((op, n) => {
      const id = `${setup.id}-${n + 1}-${op.kind}`;
      const color = op.kind === "facing" ? FACING : op.kind === "roughing" ? ROUGHING : PALETTE[next++ % PALETTE.length];
      operations.set(id, { ...op, id, setup, color, name: operationName(op, setup, data.plan), time: 0 });
      for (const fid of op.features || []) {
        const feature = features.get(fid);
        if (!feature) continue;
        if (!feature.operations.length) feature.color = color;
        feature.operations.push(id);
      }
    });
  }
  const skipped = new Map(data.plan.skipped.map((s) => [s.feature, s.reason]));
  for (const f of features.values()) f.skipped = skipped.get(f.id);
  const covered = new Set(data.plan.covered_by_roughing);
  for (const f of features.values()) f.covered = covered.has(f.id);
  describeRoughed(features, data);

  const path = readMoves(data, operations);
  const m = { data, operations, features, ...path };
  for (const line of m.lines) {
    if (line.op && line.seconds) operations.get(line.op).time += line.seconds;
  }
  compressTimeline(m);
  buildRows(m);
  return m;
}

// The plan's `covered_by_roughing` knows the feature's faces, not the tool: a Ø12 mill does not
// get into an 8 mm notch. What is too narrow says so, and stands out on the part.
function describeRoughed(features, data) {
  const mills = data.tools.filter((t) => t.type === "end_mill").map((t) => t.diameter);
  const mill = mills.length ? Math.max(...mills) : null;
  const roughs = data.plan.setups.some((s) => s.operations.some((o) => o.kind === "roughing"));
  const wallOnFlat = data.plan.setups.some((s) => s.operations.some((o) => o.kind === "wall_finish" && o.on_flat));
  for (const f of features.values()) {
    if (f.operations.length) continue;
    const width = f.record?.width;
    if (roughs && f.covered && mill && width && width < mill) {
      f.notCut = true;
      f.color = NOT_CUT;
      f.note = `narrower than the ⌀${trim(mill)} mill, so not cut to size`;
    } else if (f.covered) {
      f.color = ROUGHED;
      f.note = f.family === "polygonal_bosses" && wallOnFlat ? "roughed, then its walls finished"
        : f.family === "fillets" ? "roughed, finished only where a wall or flat pass reaches it"
        : "roughed, keeps the roughing allowance";
    } else {
      f.note = f.skipped || "not planned";
    }
  }
}

// What the list of moves shows: camlib's moves, with a heading where each setup and operation starts.
function buildRows(m) {
  const rows = [];
  let program = null, op = null;
  for (const line of m.lines) {
    if (line.program !== program && m.data.programs.length > 1) {
      rows.push({ head: `The ${line.program} setup`, part: true, line: line.n });
    }
    if (line.program !== program || line.op !== op) {
      program = line.program; op = line.op;
      const o = m.operations.get(op), t = line.tool;
      rows.push({ head: `${o?.name ?? op}${t ? ` · T${t.number} ${t.id}, ⌀${trim(t.diameter)}` : ""}`, line: line.n, key: op });
    }
    line.row = rows.length;
    rows.push({ line: line.n });
  }
  m.rows = rows;
}

// Roughing can be 90% of the machining time, which would make the holes flash past. On the
// timeline and in playback an operation takes the square root of its time; the status line
// still gives the estimate at the real feed rates.
function compressTimeline(m) {
  for (const op of m.operations.values()) op.span = Math.sqrt(op.time);
  let end = 0;
  for (const s of m.segments) {
    const op = m.operations.get(s.op);
    end += s.seconds * (op && op.time ? op.span / op.time : 0);
    s.end = end;
  }
  m.total = end;
}

// Setup coordinates -> model coordinates: the rotation's inverse is its transpose.
function toModel(setup, p) {
  const r = setup.rotation, o = setup.origin_model;
  return [
    o[0] + r[0][0] * p[0] + r[1][0] * p[1] + r[2][0] * p[2],
    o[1] + r[0][1] * p[0] + r[1][1] * p[1] + r[2][1] * p[2],
    o[2] + r[0][2] * p[0] + r[1][2] * p[1] + r[2][2] * p[2],
  ];
}

const MOVE_WORDS = {
  rapid: "Rapid", cut: "Cut", plunge: "Plunge", lead: "Lead", link: "Link", retract: "Retract", tap: "Tap", shift: "Shift", thread: "Thread",
};
const xyz = (p) => `X${p[0].toFixed(3)} Y${p[1].toFixed(3)} Z${p[2].toFixed(3)}`;

// camlib's moves, each drawn as the straight pieces its points make (an arc's points lie on it).
function readMoves(data, operations) {
  const toolById = new Map(data.tools.map((t) => [t.id, t]));
  const rapidRate = data.rapid_mm_min || 5000;
  const lines = [], segments = [], positions = [], local = [];
  let machining = 0;

  for (const program of data.programs) {
    const setup = data.plan.setups.find((s) => s.id === program.setup);
    for (let move of program.moves) {
      const end = move.points[move.points.length - 1];
      // A copy in a layout (".copy2") and a spot-drill pass ("-spot_drill-1") belong to the plan's operation.
      // A copy's moves are matched to its features as the plan's copy has them: moved back by its offset.
      let back = [0, 0];
      const copy = /\.copy(\d+)$/.exec(move.op || "");
      if (copy) {
        const offset = setup?.copies?.[Number(copy[1]) - 1], rotation = setup?.rotation;
        if (offset && rotation) back = [0, 1].map((i) => rotation[i].reduce((sum, v, j) => sum + v * offset[j], 0));
        move = { ...move, op: move.op.replace(/\.copy\d+$/, "") };
      }
      if (move.op?.includes("-spot_drill-")) move = { ...move, op: move.op.split("-spot_drill-")[0] + "-spot_drill" };
      const tool = toolById.get(move.tool) || null;
      const curve = move.curve === "line" ? "" : ` ${move.curve}`;
      const text = `${MOVE_WORDS[move.kind] || move.kind}${curve}  ${xyz(end)}${move.feed ? ` F${move.feed}` : ""}`;
      const line = { text, move, tool, program: program.setup, n: lines.length, first: segments.length, last: segments.length - 1 };
      lines.push(line);
      line.op = move.op;
      line.feature = nearestFeature(operations.get(move.op), [end[0] - back[0], end[1] - back[1]]);
      line.rapid = move.kind === "rapid";
      const rate = line.rapid ? rapidRate : move.feed || rapidRate;
      let length = 0;
      for (let i = 1; i < move.points.length; i++) {
        const from = move.points[i - 1], to = move.points[i];
        const d = Math.hypot(to[0] - from[0], to[1] - from[1], to[2] - from[2]);
        length += d;
        const seconds = d / rate * 60;
        machining += seconds;
        segments.push({ kind: move.kind, line: line.n, op: line.op, feature: line.feature, rapid: line.rapid, tool, setup, seconds, machining });
        positions.push(...toModel(setup, from), ...toModel(setup, to));
        local.push(...from, ...to);
      }
      line.seconds = length / rate * 60;
      line.last = segments.length - 1;
    }
  }
  findLayers(segments, local);
  return { lines, segments, positions: new Float32Array(positions), local: new Float32Array(local), machining };
}

// Use setup-local tool Z, including flipped setups. Vertical entries and rapids are not
// cutting layers. Keep ranges once, so playback only compares the cached layer identity.
function findLayers(segments, local) {
  let layer = null;
  const tolerance = 1e-4;
  segments.forEach((s, i) => {
    const at = 6 * i, z = local[at + 2];
    const planar = ["cut", "lead", "link"].includes(s.kind) && Math.abs(z - local[at + 5]) <= tolerance
      && Math.hypot(local[at] - local[at + 3], local[at + 1] - local[at + 4]) > tolerance;
    if (!planar) { s.layer = null; return; }
    if (!layer || layer.op !== s.op || Math.abs(layer.z - z) > tolerance) {
      layer = { op: s.op, z, start: i, end: i };
    }
    layer.end = i;
    s.layer = layer;
  });
}

function nearestFeature(op, point) {
  if (op?.kind === "slot" || op?.kind === "notch" || op?.kind === "v_channel") return op.features[0];
  if (op?.kind === "edge_chamfer") return null;
  if (!op?.centers) return null;
  let best = null, bestD = Infinity;
  op.centers.forEach((c, i) => {
    const d = Math.hypot(point[0] - c[0], point[1] - c[1]);
    if (d < bestD) { bestD = d; best = op.features[i]; }
  });
  return bestD <= (op.diameter ?? op.start_diameter) ? best : null;
}

// ------------------------------------------------------------------------------------------
// Left: the part in three-cad-viewer, one leaf per feature
// ------------------------------------------------------------------------------------------

const ROOT = "Part";
let cadDisplay = null, viewer = null, syncing = false;
let leafByFeature = new Map(), featureByLeaf = new Map();

const leafName = (id) => id.replace(/[^\w-]/g, "_");

function shapeOfFaces(mesh, faceIds, edges) {
  const vertices = [], normals = [], triangles = [], perFace = [];
  for (const faceId of faceIds) {
    const [start, count] = mesh.faces[faceId] || [0, 0];
    if (!count) continue;
    const remap = new Map();
    const faceNormals = [];
    for (let t = start; t < start + count; t++) {
      const ids = [mesh.indices[3 * t], mesh.indices[3 * t + 1], mesh.indices[3 * t + 2]];
      const [p, q, r] = ids.map((i) => mesh.positions.slice(3 * i, 3 * i + 3));
      const u = [q[0] - p[0], q[1] - p[1], q[2] - p[2]], v = [r[0] - p[0], r[1] - p[1], r[2] - p[2]];
      const n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
      for (const i of ids) {
        if (!remap.has(i)) {
          remap.set(i, vertices.length / 3);
          vertices.push(...mesh.positions.slice(3 * i, 3 * i + 3));
          faceNormals.push([0, 0, 0]);
          normals.push(0, 0, 0);
        }
        const k = remap.get(i), base = vertices.length / 3 - faceNormals.length;
        const sum = faceNormals[k - base];
        sum[0] += n[0]; sum[1] += n[1]; sum[2] += n[2];
        triangles.push(k);
      }
    }
    const base = vertices.length / 3 - faceNormals.length;
    faceNormals.forEach((n, i) => {
      const len = Math.hypot(...n) || 1;
      normals[3 * (base + i)] = n[0] / len;
      normals[3 * (base + i) + 1] = n[1] / len;
      normals[3 * (base + i) + 2] = n[2] / len;
    });
    perFace.push(count);
  }
  return {
    vertices, normals, triangles, edges,
    obj_vertices: [],
    face_types: perFace.map(() => 0),
    edge_types: Array(edges.length / 6).fill(0),
    triangles_per_face: perFace,
    segments_per_edge: Array(edges.length / 6).fill(1),
  };
}

function edgeSegments(mesh) {
  const out = [];
  for (const polyline of mesh.edges || []) {
    for (let i = 0; i + 5 < polyline.length; i += 3) out.push(...polyline.slice(i, i + 6));
  }
  return out;
}

const LOC = [[0, 0, 0], [0, 0, 0, 1]];

function leaf(parent, name, shape, color, hasEdges) {
  return {
    version: 3, id: `${parent}/${name}`, name, type: "shapes", subtype: "solid", shape,
    state: [1, hasEdges ? 1 : 3], color, alpha: 1, texture: null, loc: LOC, renderback: false, accuracy: null, bb: null,
  };
}

function buildShapes(m) {
  const mesh = m.data.mesh;
  leafByFeature = new Map();
  featureByLeaf = new Map();
  const rootId = `/${ROOT}`;
  const used = new Set(), parts = [];
  for (const f of m.features.values()) {
    const faces = (f.faces || []).filter((i) => !used.has(i));
    if (!faces.length) continue;
    faces.forEach((i) => used.add(i));
    const name = leafName(f.id);
    parts.push(leaf(rootId, name, shapeOfFaces(mesh, faces, []), f.color, false));
    leafByFeature.set(f.id, `${rootId}/${name}`);
    featureByLeaf.set(name, f.id);
  }
  const rest = mesh.faces.map((_, i) => i).filter((i) => !used.has(i));
  parts.unshift(leaf(rootId, "Body", shapeOfFaces(mesh, rest, edgeSegments(mesh)), BODY, true));
  const [lo, hi] = mesh.bbox;
  return {
    version: 3, id: rootId, name: ROOT, loc: LOC, normal_len: 0, parts,
    bb: { xmin: lo[0], ymin: lo[1], zmin: lo[2], xmax: hi[0], ymax: hi[1], zmax: hi[2] },
  };
}

function showPart(m) {
  const box = $("cad").parentElement.getBoundingClientRect();
  const size = { cadWidth: Math.floor(box.width), height: Math.floor(box.height), treeWidth: 0 };
  if (!cadDisplay) {
    cadDisplay = new Display($("cad"), {
      ...size, theme: "dark", glass: true, tools: false, measureTools: false, selectTool: false,
      explodeTool: false, zebraTool: false, studioTool: false, pinning: false,
    });
    viewer = new Viewer(cadDisplay, size, onCadChange);
  } else {
    viewer.clear();
  }
  viewer.render(buildShapes(m), {
    ambientIntensity: 1.1, directIntensity: 1.2, metalness: 0.3, roughness: 0.65,
    edgeColor: 0x20262e, defaultOpacity: 0.5, normalLen: 0,
  }, { target: [...centre(m)], up: "Z", ortho: true, control: "orbit", axes: false, axes0: false, grid: [false, false, false] });
  viewer.setTheme("dark");
  fitCadMarker(box.width);
  viewer.presetCamera("iso", fitZoom(m));
}

// three-cad-viewer frames the part; the toolpaths go past it, so both views start zoomed out
// far enough to show them.
function fitZoom(m) {
  const [lo, hi] = m.data.mesh.bbox;
  const c = centre(m), part = Math.hypot(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]) / 2;
  let reach = part;
  for (let i = 0; i < m.positions.length; i += 3) {
    reach = Math.max(reach, Math.hypot(m.positions[i] - c[0], m.positions[i + 1] - c[1], m.positions[i + 2] - c[2]));
  }
  for (const setup of m.data.plan.setups) {
    for (const box of [...(setup.clamping?.jaws || []), ...(setup.clamping?.parallels || [])]) {
      for (let i = 0; i < 8; i++) {
        const p = toModel(setup, box.min.map((v, k) => i & (1 << k) ? box.max[k] : v));
        reach = Math.max(reach, Math.hypot(...p.map((v, k) => v - c[k])));
      }
    }
  }
  return part / reach;
}

function centre(m) {
  const [lo, hi] = m.data.mesh.bbox;
  return [(lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, (lo[2] + hi[2]) / 2];
}

function onCadChange(change) {
  if (change.position || change.quaternion || change.zoom || change.target) copyCameraFromCad();
}

// The feature under the pointer, from three-cad-viewer's own hover pick.
function featureUnderPointer() {
  const info = viewer?.lastObject?.info;
  const path = info?.solidPath ?? info?.path ?? "";
  for (const part of path.split("/").reverse()) {
    if (featureByLeaf.has(part)) return featureByLeaf.get(part);
  }
  return null;
}

let hoverInCad = false;
function initCadLinks() {
  const host = $("cad");
  let queued = false, downAt = null;
  host.addEventListener("pointermove", (event) => {
    if (event.pointerType === "touch" || event.buttons || queued) return;
    queued = true;
    // The viewer's own hover pick is debounced, so read its answer a moment later.
    hoverInCad = true;
    setTimeout(() => {
      queued = false;
      if (hoverInCad) setFocus(featureUnderPointer());
    }, 80);
  });
  host.addEventListener("pointerleave", () => {
    hoverInCad = false;
    setFocus(null);
    litCad = undefined;  // the viewer keeps its last hover lit until told otherwise
    highlightCad();
  });
  host.addEventListener("pointerdown", (event) => { downAt = [event.clientX, event.clientY]; });
  host.addEventListener("pointerup", (event) => {
    if (!downAt || Math.hypot(event.clientX - downAt[0], event.clientY - downAt[1]) >= 4) return;
    if (event.pointerType !== "touch") {
      setPin(featureUnderPointer());
      return;
    }
    setPin(featureAtTap(event));
  });
}

// A touch has no hover for the viewer to have picked from. The right view holds the same mesh in
// the same camera, so look there, nearest first, as a finger is wider than a small hole.
function featureAtTap(event) {
  const rect = $("cad").getBoundingClientRect();
  const ray = new THREE.Raycaster();
  const faces = model.data.mesh.faces;
  const around = [[0, 0]];
  for (const radius of [2, 4, 6, 8, 10, 12]) {
    for (let i = 0; i < 12; i++) around.push([radius * Math.cos(i * Math.PI / 6), radius * Math.sin(i * Math.PI / 6)]);
  }
  for (const [dx, dy] of around) {
    const x = (event.clientX + dx - rect.left) / rect.width * 2 - 1;
    const y = -(event.clientY + dy - rect.top) / rect.height * 2 + 1;
    ray.setFromCamera(new THREE.Vector2(x, y), right.camera);
    const hit = ray.intersectObject(right.ghost)[0];
    if (!hit) continue;
    const face = faces.findIndex(([start, count]) => hit.faceIndex >= start && hit.faceIndex < start + count);
    const feature = [...model.features.values()].find((f) => f.faces?.includes(face));
    if (feature) return feature.id;
  }
  return null;
}

// The viewer's axes marker has a fixed size, which would cover much of a small view.
function fitCadMarker(width) {
  viewer.rendered.orientationMarker.setVisible(width >= 300);
}

// ------------------------------------------------------------------------------------------
// Right: the toolpaths in three.js, in the same camera
// ------------------------------------------------------------------------------------------

const right = { scene: null, renderer: null, camera: null, controls: null, future: null, done: null, ghost: null, tool: null };

function initRight() {
  const host = $("gcode-view");
  right.renderer = new THREE.WebGLRenderer({ antialias: true });
  right.renderer.setPixelRatio(devicePixelRatio);
  right.renderer.setClearColor(0x12161c);
  host.append(right.renderer.domElement);
  right.scene = new THREE.Scene();
  right.scene.add(new THREE.AmbientLight(0xffffff, 1.4));
  const sun = new THREE.DirectionalLight(0xffffff, 1.2);
  sun.position.set(1, -1, 2);
  right.scene.add(sun);
  right.camera = new THREE.OrthographicCamera(-1, 1, 1, -1, 0.1, 10000);
  right.camera.up.set(0, 0, 1);
  resetRightControls();
  const pointer = new THREE.Vector2();
  const ray = new THREE.Raycaster();
  let queued = false, downAt = null;
  // Hover finds features only: facing and roughing lines cover the whole view, and would dim
  // everything else wherever the pointer went. A click can also pick those operations.
  const pick = (event, featuresOnly) => {
    if (!right.future || !model) return null;
    const rect = right.renderer.domElement.getBoundingClientRect();
    pointer.set((event.clientX - rect.left) / rect.width * 2 - 1, -(event.clientY - rect.top) / rect.height * 2 + 1);
    const pixels = event.pointerType === "touch" ? 12 : 3;
    ray.params.Line.threshold = pixels * (right.camera.top - right.camera.bottom) / right.camera.zoom / rect.height;
    ray.setFromCamera(pointer, right.camera);
    const hits = ray.intersectObject(right.future)
      .map((hit) => model.segments[Math.floor(hit.index / 2)])
      .filter((segment) => segment && !segment.rapid);
    const feature = hits.find((segment) => segment.feature);
    if (feature) return feature.feature;
    return featuresOnly || !hits.length ? null : hits[0].op;
  };
  host.addEventListener("pointermove", (event) => {
    if (event.buttons || queued) return;
    queued = true;
    requestAnimationFrame(() => { queued = false; setFocus(pick(event, true)); });
  });
  host.addEventListener("pointerleave", () => setFocus(null));
  host.addEventListener("pointerdown", (event) => { downAt = [event.clientX, event.clientY]; });
  host.addEventListener("pointerup", (event) => {
    if (downAt && Math.hypot(event.clientX - downAt[0], event.clientY - downAt[1]) < 4) setPin(pick(event));
  });
}

// OrbitControls caches the up axis at construction. Rebuild it after a setup turn.
function resetRightControls() {
  const target = right.controls?.target.clone() || new THREE.Vector3();
  right.controls?.dispose();
  right.controls = new OrbitControls(right.camera, right.renderer.domElement);
  right.controls.target.copy(target);
  right.controls.update();
  right.controls.addEventListener("change", () => {
    drawRight();
    copyCameraToCad();
  });
}

// three-cad-viewer 5.1.3 supports named Y/Z up presets, not an arbitrary setup up.
// Keep its normal orientation while the simulation is turned, and reconnect on return.
function shareCamera() {
  return !right.turn && (!right.setup || new THREE.Vector3(...right.setup.rotation[2]).distanceTo(new THREE.Vector3(0, 0, 1)) < 1e-6);
}

function setupOrientation(setup) {
  if (!setup) return new THREE.Quaternion();
  const r = setup.rotation;
  return new THREE.Quaternion().setFromRotationMatrix(new THREE.Matrix4().set(
    r[0][0], r[1][0], r[2][0], 0,
    r[0][1], r[1][1], r[2][1], 0,
    r[0][2], r[1][2], r[2][2], 0,
    0, 0, 0, 1));
}

function finishSetupTurn() {
  if (!right.turn) return;
  const turn = right.turn;
  cancelAnimationFrame(turn.frame);
  right.camera.position.copy(turn.offset).applyQuaternion(turn.rotation).add(turn.target);
  right.camera.up.copy(turn.up).applyQuaternion(turn.rotation);
  right.camera.quaternion.copy(turn.rotation).multiply(turn.quaternion);
  right.camera.updateMatrixWorld();
  resetRightControls();
  right.turn = null;
  for (const [setup] of right.fixtures || []) setFixtureState(setup, 0, 1, setup === right.setup);
  if (right.tool) right.tool.visible = time > 0 && time < model.total;
  copyCameraToCad();
  drawRight();
  drawStatus();
}

// Opening is measured in setup coordinates, then rotated into model coordinates.
function movingJaw(clamping) {
  const match = /^([xyz])\.(min|max)$/.exec(clamping?.fixed_jaw || "");
  if (!match || (clamping.jaws?.length || 0) < 2) return null;
  const axis = "xyz".indexOf(match[1]);
  const sorted = [...clamping.jaws].sort((a, b) => a.min[axis] + a.max[axis] - b.min[axis] - b.max[axis]);
  const fixed = match[2] === "min" ? sorted[0] : sorted.at(-1);
  const box = match[2] === "min" ? sorted.at(-1) : sorted[0];
  const offset = [0, 0, 0];
  offset[axis] = Math.sign(box.min[axis] + box.max[axis] - fixed.min[axis] - fixed.max[axis]) * 15;
  return { fixed, box, offset };
}

function setFixtureState(setup, open, opacity, visible = true) {
  const group = right.fixtures?.get(setup);
  if (!group) return;
  group.visible = visible && opacity > 0;
  for (const body of group.children) {
    if (body.userData.openOffset) body.position.copy(body.userData.openOffset).multiplyScalar(open);
    body.material.opacity = opacity;
    if (body.material.transparent !== (opacity < 1)) body.material.needsUpdate = true;
    body.material.transparent = opacity < 1;
    body.material.depthWrite = opacity === 1;
  }
}

function clampingStatus(setup) {
  const c = setup.clamping, grip = c?.grip_height_mm;
  let text = `Clamping${grip != null ? `: grip ${trim(grip)} mm` : ""}`;
  const height = c?.parallels_size?.height_mm;
  if (c?.parallels?.length) text += height != null ? ` on ${trim(height)} mm parallels` : " on parallels";
  else text += " without modelled parallels";
  return text;
}

function showSetup(setup, animate = false) {
  if (!animate) finishSetupTurn();
  if (setup === right.setup) return;
  finishSetupTurn();
  const previous = right.setup;
  right.setup = setup;
  for (const [s] of right.fixtures || []) setFixtureState(s, 0, 1, s === setup);
  if (!setup) return;
  const rotation = setupOrientation(setup).multiply(setupOrientation(previous).invert());
  const camera = right.camera, target = right.controls.target.clone();
  const oldGroup = right.fixtures?.get(previous), newGroup = right.fixtures?.get(setup);
  const unclamp = oldGroup?.userData.moving ? 600 : 0;
  const remove = oldGroup?.children.length ? 200 : 0;
  const seat = newGroup?.children.length ? 200 : 0;
  const clamp = newGroup?.userData.moving ? 600 : 0;
  const turnAt = unclamp + remove, seatAt = turnAt + 1000, clampAt = seatAt + seat;
  right.turn = { rotation, target, offset: camera.position.clone().sub(target),
    up: camera.up.clone(), quaternion: camera.quaternion.clone(), start: performance.now(), frame: null };
  right.controls.enabled = false;
  if (right.tool) right.tool.visible = false;  // the cutter is withdrawn throughout the setup change
  if (!animate) { finishSetupTurn(); return; }
  const turn = right.turn;
  const fraction = (elapsed, start, duration) => duration ? Math.max(0, Math.min(1, (elapsed - start) / duration)) : +(elapsed >= start);
  const step = (now) => {
    if (right.turn !== turn) return;
    const elapsed = now - turn.start;
    if (elapsed >= clampAt + clamp) { finishSetupTurn(); return; }
    setFixtureState(previous, fraction(elapsed, 0, unclamp), 1 - fraction(elapsed, unclamp, remove));
    setFixtureState(setup, 1 - fraction(elapsed, clampAt, clamp), fraction(elapsed, seatAt, seat));
    const t = fraction(elapsed, turnAt, 1000);
    const q = new THREE.Quaternion().slerp(turn.rotation, t * t * (3 - 2 * t));
    camera.position.copy(turn.offset).applyQuaternion(q).add(turn.target);
    camera.up.copy(turn.up).applyQuaternion(q);
    camera.quaternion.copy(q).multiply(turn.quaternion);
    camera.updateMatrixWorld();
    turn.status = elapsed < turnAt ? `Unclamping (setup ${previous.id})`
      : elapsed < clampAt ? `Turning the part for setup ${setup.id}` : clampingStatus(setup);
    turn.noteSetup = elapsed < turnAt ? previous : setup;
    drawStatus();
    drawRight();
    turn.frame = requestAnimationFrame(step);
  };
  step(turn.start);
}

function clampingNote(setup) {
  const c = setup?.clamping, notes = [];
  if (c && !c.parallels?.length && c.parallels_size?.height_mm === null) notes.push("Support not modelled or checked");
  if (Object.values(setup?.zero?.xy?.axes || {}).some((a) => a.method === "part_stop_contact")) notes.push("Part stop not checked");
  return notes.join(" · ");
}

function showFixtures(m) {
  if (right.fixtures) for (const group of right.fixtures.values()) {
    right.scene.remove(group);
    group.traverse((body) => { body.geometry?.dispose(); body.material?.dispose(); });
  }
  right.fixtures = new Map();
  for (const setup of m.data.plan.setups) {
    const group = new THREE.Group(), c = setup.clamping;
    group.visible = false;
    const jaws = c?.jaws || [], moving = movingJaw(c);
    const fixed = moving?.fixed || (c?.fixed_jaw && jaws.length === 1 ? jaws[0] : null);
    group.userData.moving = Boolean(moving);
    for (const box of [...jaws, ...(c?.parallels || [])]) {
      const size = box.max.map((v, k) => v - box.min[k]);
      const geometry = new THREE.BoxGeometry(...size);
      // Transform every vertex with the same setup->model mapping as the toolpaths.
      const positions = geometry.getAttribute("position");
      for (let i = 0; i < positions.count; i++) {
        const p = [positions.getX(i), positions.getY(i), positions.getZ(i)];
        positions.setXYZ(i, ...toModel(setup, p.map((v, k) => v + (box.min[k] + box.max[k]) / 2)));
      }
      geometry.computeVertexNormals();
      const body = new THREE.Mesh(geometry, new THREE.MeshLambertMaterial({ color: box === fixed ? 0x65788b : jaws.includes(box) ? 0x536171 : 0x87919b }));
      if (box === moving?.box) {
        body.userData.openOffset = new THREE.Vector3(...toModel(setup, moving.offset))
          .sub(new THREE.Vector3(...toModel(setup, [0, 0, 0])));
      }
      group.add(body);
    }
    right.fixtures.set(setup, group);
    right.scene.add(group);
  }
}

function drawRight() {
  if (!right.renderer) return;
  right.block?.aim(right.camera);
  right.renderer.render(right.scene, right.camera);
}

function resizeRight() {
  const box = $("gcode-view").getBoundingClientRect();
  right.renderer.setSize(box.width, box.height);
  right.focus?.material.resolution.set(box.width, box.height);
  const half = (right.camera.top - right.camera.bottom) / 2, aspect = box.width / box.height;
  right.camera.left = -half * aspect; right.camera.right = half * aspect;
  right.camera.updateProjectionMatrix();
  copyCameraFromCad();
  drawRight();
}

function copyCameraFromCad() {
  if (!viewer?.ready || syncing || !shareCamera()) return;
  const from = viewer.rendered.camera.getCamera(), to = right.camera;
  const box = $("gcode-view").getBoundingClientRect();
  const half = (from.top - from.bottom) / 2, aspect = box.width / box.height;
  syncing = true;
  to.position.set(from.position.x, from.position.y, from.position.z);
  to.quaternion.set(from.quaternion.x, from.quaternion.y, from.quaternion.z, from.quaternion.w);
  to.left = -half * aspect; to.right = half * aspect; to.top = half; to.bottom = -half;
  to.near = from.near; to.far = from.far; to.zoom = from.zoom;
  to.updateProjectionMatrix();
  to.updateMatrixWorld();
  const target = viewer.getCameraTarget();
  right.controls.target.set(target[0], target[1], target[2]);
  drawRight();
  syncing = false;
}

function copyCameraToCad() {
  if (!viewer?.ready || syncing || !shareCamera()) return;
  syncing = true;
  const c = right.camera, t = right.controls.target;
  viewer.setCameraTarget([t.x, t.y, t.z], false);
  viewer.setCameraPosition([c.position.x, c.position.y, c.position.z], false, false);
  viewer.setCameraZoom(c.zoom, false);
  syncing = false;
}

function showToolpaths(m) {
  showFixtures(m);
  for (const key of ["future", "done", "focus", "ghost", "tool", "edges", "stock"]) {
    if (right[key]) { right.scene.remove(right[key]); right[key] = null; }
  }
  if (right.block) {
    right.scene.remove(right.block.mesh);
    right.block.dispose();
    right.block = null;
  }
  try {
    right.block = createStock(m, toModel);
    right.block.mesh.visible = showStock;
    right.scene.add(right.block.mesh);
  } catch (error) {
    console.error("no stock view:", error);
  }
  const mesh = m.data.mesh;
  const body = new THREE.BufferGeometry();
  body.setAttribute("position", new THREE.BufferAttribute(new Float32Array(mesh.positions), 3));
  body.setIndex(mesh.indices);
  body.computeVertexNormals();
  right.ghost = new THREE.Mesh(body, new THREE.MeshLambertMaterial({ color: 0x4a5462, transparent: true, opacity: 0.35, depthWrite: false, side: THREE.DoubleSide }));
  right.scene.add(right.ghost);

  const edges = new THREE.BufferGeometry();
  edges.setAttribute("position", new THREE.BufferAttribute(new Float32Array(edgeSegments(mesh)), 3));
  right.edges = new THREE.LineSegments(edges, new THREE.LineBasicMaterial({ color: 0x626d7c }));
  right.scene.add(right.edges);

  const stockSetup = m.data.plan.setups.find((s) => s.zero === "stock") || m.data.plan.setups[0];
  if (stockSetup) {
    const a = toModel(stockSetup, stockSetup.stock.min), b = toModel(stockSetup, stockSetup.stock.max);
    const box = new THREE.Box3(new THREE.Vector3(...a), new THREE.Vector3(...a)).expandByPoint(new THREE.Vector3(...b));
    right.stock = new THREE.Box3Helper(box, 0x3a4350);
    right.scene.add(right.stock);
  }

  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute("position", new THREE.BufferAttribute(m.positions, 3));
  // RGBA per vertex: what is still to come is faint, except the holes, which would otherwise
  // be lost among thousands of roughing lines.
  m.futureColors = new THREE.BufferAttribute(new Float32Array(m.positions.length / 3 * 4), 4);
  m.doneColors = new THREE.BufferAttribute(new Float32Array(m.positions.length / 3 * 4), 4);
  geometry.setAttribute("color", m.futureColors);
  right.future = new THREE.LineSegments(geometry, new THREE.LineBasicMaterial({ vertexColors: true, transparent: true, depthWrite: false }));
  const done = new THREE.BufferGeometry();
  done.setAttribute("position", geometry.getAttribute("position"));
  done.setAttribute("color", m.doneColors);
  right.done = new THREE.LineSegments(done, new THREE.LineBasicMaterial({ vertexColors: true, transparent: true, depthWrite: false }));
  right.scene.add(right.future, right.done);

  right.focus = new LineSegments2(new LineSegmentsGeometry(), new LineMaterial({ linewidth: 3, color: 0xffffff }));
  right.focus.visible = false;
  right.focus.frustumCulled = false;
  right.scene.add(right.focus);

  const shaft = new THREE.CylinderGeometry(1, 1, 1, 24);
  shaft.rotateX(Math.PI / 2);
  shaft.translate(0, 0, 0.5);
  right.tool = new THREE.Mesh(shaft, new THREE.MeshLambertMaterial({ color: 0xffffff, transparent: true, opacity: 0.55 }));
  right.scene.add(right.tool);
}

function paintToolpaths() {
  if (!model?.futureColors) return;
  const key = activeFocus(), c = new THREE.Color(), rapid = new THREE.Color(RAPID);
  // While playing, the operation being cut stands out from what is around it.
  const index = currentSegment();
  const current = showCurrent && !key && (playing || time > 0) && index >= 0 ? model.segments[index].op : null;
  paintedOp = current;
  paintedLayer = current ? model.segments[index].layer : null;
  const future = model.futureColors.array, done = model.doneColors.array;
  const focused = [];
  let focusColor = null;
  model.segments.forEach((s, i) => {
    const op = model.operations.get(s.op);
    const matches = key && (s.feature === key || s.op === key);
    if (s.rapid) c.copy(rapid);
    else c.set(op?.color || UNPLANNED);
    const wholePart = op && !op.features?.length;
    let a = s.rapid ? 0.28 : wholePart ? 0.13 : 0.9, b = s.rapid ? 0.45 : wholePart ? 0.3 : 0.9;
    if (key && !matches) { a *= 0.25; b *= 0.2; }
    if (current) {
      if (s.op === current) {
        if (!wholePart || (paintedLayer && s.layer === paintedLayer)) {
          a = s.rapid ? a : 0.75; b = s.rapid ? b : 0.95;
        }
      }
      else { a *= 0.2; b *= 0.25; }
    }
    if (s.rapid && !showRapids) { a = 0; b = 0; }
    // With the block drawn, what has been cut is shown by the block; its paths would only hide it.
    if (showStock && right.block && s.op !== current && !matches) b = 0;
    // So are the finished layers of a whole-part operation being cut: stacked, they hide the block.
    if (showStock && right.block && s.op === current && wholePart && (!paintedLayer || s.layer !== paintedLayer)) b = 0;
    for (let v = 0; v < 2; v++) {
      future.set([c.r, c.g, c.b, a], 8 * i + 4 * v);
      done.set([c.r, c.g, c.b, b], 8 * i + 4 * v);
    }
    if (matches && !s.rapid) {
      focusColor ??= op?.color || UNPLANNED;
      for (let k = 0; k < 6; k++) focused.push(model.positions[6 * i + k]);
    }
  });
  model.futureColors.needsUpdate = true;
  model.doneColors.needsUpdate = true;
  right.focus.visible = focused.length > 0;
  if (focused.length) {
    right.focus.geometry.dispose();
    right.focus.geometry = new LineSegmentsGeometry().setPositions(focused);
    right.focus.material.color.set(focusColor);
    const operation = model.operations.get(key);  // whole-part paths are too dense to draw bold
    right.focus.material.linewidth = operation && !operation.features?.length ? 1 : 3;
  }
  drawRight();
}

// ------------------------------------------------------------------------------------------
// The feature list, the list of moves and the timeline
// ------------------------------------------------------------------------------------------


function rowEvents(el, key) {
  el.dataset.key = key;
  el.addEventListener("pointerenter", () => setFocus(key));
  el.addEventListener("pointerleave", () => setFocus(null));
  el.addEventListener("focus", () => setFocus(key));
  el.addEventListener("blur", () => setFocus(null));
  el.addEventListener("click", () => setPin(pinKey === key ? null : key));
}

function button(className, html, key) {
  const el = document.createElement("button");
  el.type = "button"; el.className = className; el.innerHTML = html;
  rowEvents(el, key);
  return el;
}


function buildFeatureList(m) {
  // Keep the scroll panel separate from the auto-height column content.
  const host = document.createElement("div");
  host.className = "feature-columns";
  $("features").replaceChildren(host);
  const head = (text) => { const d = document.createElement("div"); d.className = "side-head"; d.textContent = text; host.append(d); };
  // Keep selection and disclosure as sibling buttons: expanding never selects an operation.
  let instancesId = 0;
  const compactRow = ({ name, color, count, time, detail, key, keyAlso, notCut, members }) => {
    const entry = document.createElement("div");
    entry.className = "feature-entry";
    const line = document.createElement("div");
    line.className = "feature-line";
    const html = `<span class="swatch" style="background:${color}"></span><span class="name">${escapeHtml(name)}</span>`
      + (count != null ? `<span class="feature-count">×${count}</span>` : "")
      + (time != null ? `<span class="feature-time">${escapeHtml(time)}</span>` : "");
    const className = `feature-row${notCut ? " not-cut" : ""}`;
    const select = key ? button(className, html, key) : document.createElement("button");
    if (!key) {
      select.type = "button"; select.className = className; select.innerHTML = html;
    }
    if (keyAlso) select.dataset.keyAlso = keyAlso;
    if (members?.length > 1) select.dataset.members = JSON.stringify(members);
    const description = [name, count != null ? `×${count}` : null, detail, time].filter(Boolean).join(", ");
    select.title = description;
    select.setAttribute("aria-label", description);
    line.append(select);
    entry.append(line);
    if (members?.length > 1) {
      const chips = document.createElement("div");
      chips.className = "chips";
      chips.id = `feature-instances-${++instancesId}`;
      chips.hidden = true;
      members.forEach((fid, i) => {
        const chip = button("chip", String(i + 1), fid);
        chip.setAttribute("aria-label", `${name}, number ${i + 1}`);
        chips.append(chip);
      });
      const toggle = document.createElement("button");
      toggle.type = "button"; toggle.className = "feature-toggle";
      const expand = () => {
        chips.hidden = !chips.hidden;
        for (const control of key ? [toggle] : [toggle, select]) {
          control.setAttribute("aria-expanded", String(!chips.hidden));
        }
        toggle.textContent = chips.hidden ? "▸" : "▾";
        toggle.setAttribute("aria-label", `${chips.hidden ? "Show" : "Hide"} instances of ${name}`);
      };
      toggle.textContent = "▸";
      toggle.setAttribute("aria-label", `Show instances of ${name}`);
      for (const control of key ? [toggle] : [toggle, select]) {
        control.setAttribute("aria-expanded", "false");
        control.setAttribute("aria-controls", chips.id);
        control.addEventListener("click", (event) => { event.stopPropagation(); expand(); });
      }
      line.append(toggle);
      entry.append(chips);
    } else {
      const space = document.createElement("span");
      space.className = "feature-toggle-space";
      space.setAttribute("aria-hidden", "true");
      line.append(space);
    }
    host.append(entry);
  };
  const ops = [...m.operations.values()];
  const holes = ops.filter((o) => o.features?.length);
  if (holes.length) head("Features");
  for (const op of holes) {
    const slot = op.kind === "slot" || op.kind === "notch" || op.kind === "v_channel", edges = op.kind === "edge_chamfer";
    const count = slot || edges ? 1 : op.features.length;
    const tool = [...m.segments].find((s) => s.op === op.id)?.tool;
    const what = op.kind === "notch" ? `to size, corners r${tool ? trim(tool.diameter / 2) : "?"}` : op.kind === "v_channel" ? `${tool ? `${tool.angle}° ${tool.id}` : "V-bit"}, to the root` : slot ? "to size" : edges ? "top edges, not the round" : `${count} ${count === 1 ? "hole" : "holes"}`;
    compactRow({ name: op.name, color: op.color, count, time: op.time ? describeTime(op.time) : "not run",
      detail: what, key: op.id, keyAlso: count === 1 ? op.features[0] : null, members: count > 1 ? op.features : null });
  }
  // Recognised, with no operation of their own: like ones together, what was not cut first.
  const others = [...m.features.values()].filter((f) => !f.operations.length);
  const rounds = (f) => f.family === "fillets" || f.family === "chamfers" || f.family === "blends";
  const groupOf = (list) => {
    const groups = new Map();
    for (const f of list) {
      const key = `${f.name}|${f.note}`;
      if (!groups.has(key)) groups.set(key, []);
      groups.get(key).push(f);
    }
    return [...groups.values()];
  };
  const row = (members) => {
    const f = members[0];
    compactRow({ name: f.name, color: f.color, count: members.length, detail: f.note,
      notCut: f.notCut, key: members.length === 1 ? f.id : null, members: members.map((member) => member.id) });
  };
  const section = (text, list) => {
    if (!list.length) return;
    head(text);
    groupOf(list).forEach(row);
  };
  section("Recognised, not cut to size", others.filter((f) => f.notCut));
  section("Recognised, left to roughing", others.filter((f) => !f.notCut && f.covered && !rounds(f)));
  section("Recognised, not cut", others.filter((f) => !f.notCut && !f.covered && !rounds(f)));

  const whole = ops.filter((o) => !o.features?.length);
  if (whole.length) head("Whole part");
  for (const op of whole) {
    compactRow({ name: op.name, color: op.color, time: describeTime(op.time), key: op.id });
  }
  section("Edges", others.filter(rounds));
}

function shortName(op) {
  const names = { spot_drill: "Spot drill", facing: "Facing", roughing: "Roughing", flats: "Flats", wall_finish: "Walls", edge_chamfer: "Chamfer", slot: "Slot", notch: op.open ? "Notch" : "Slot", v_channel: "V", thread: op.spec, counterbore: "C'bore", ream: `⌀${op.diameter} ${op.fit}` };
  return names[op.kind] || `⌀${op.diameter}`;
}

function buildTimeline(m) {
  const host = $("segments");
  host.replaceChildren();
  let start = 0;
  for (const op of m.operations.values()) {
    if (!op.time) continue;
    const el = document.createElement("button");
    el.type = "button"; el.className = "segment"; el.style.flex = `${op.span} 1 0`;
    el.setAttribute("aria-label", `Go to ${op.name}`);
    el.title = `${op.name}: ${describeTime(op.time)} est.`;
    el.innerHTML = `<span class="fill" style="background:${op.color};width:0"></span><span class="label">${op.span / m.total > 0.04 ? escapeHtml(shortName(op)) : ""}</span>`;
    const at = start;
    el.dataset.key = op.id; el.dataset.start = start; el.dataset.span = op.span;
    el.addEventListener("pointerenter", () => setFocus(op.id));
    el.addEventListener("pointerleave", () => setFocus(null));
    el.addEventListener("click", () => seek(at));
    host.append(el);
    start += op.span;
  }
}

// ------------------------------------------------------------------------------------------
// The process plan: what the planner decided and why, for a person to check
// ------------------------------------------------------------------------------------------

// The rules the planner cites, with their rationale and sources (rulebase/rules.json).
let rulesById = null;
async function loadRules() {
  if (rulesById) return rulesById;
  try {
    const doc = await (await fetch("rules.json")).json();
    rulesById = new Map(doc.rules.map((r) => [`${r.id}@${r.version}`, r]));
  } catch {
    rulesById = new Map();
  }
  return rulesById;
}

function decisionItem(d, rules, compact = false) {
  const li = document.createElement("li");
  li.className = `decision${d.superseded_by ? " superseded" : ""}`;
  const rule = rules.get(d.rule);
  const sourceTag = d.source && d.source !== "rule" ? ` <span class="tag" title="${escapeHtml(d.reason || "")}">chosen by ${escapeHtml(d.source.replace(/^agent:/, ""))}</span>` : "";
  const says = `<span class="says">${escapeHtml(d.says)}${sourceTag}${d.times ? ` <span class="tag">× ${d.times}</span>` : ""}${d.superseded_by ? ` <span class="tag" title="Replaced by ${escapeHtml(d.superseded_by)}">replaced</span>` : ""}</span>`;
  const more = document.createElement("details");
  more.className = "rule-detail";
  const statement = rule?.statement || rule?.name || rule?.rationale;
  const uses = (model?.data.plan.decisions || []).filter((x) => x.rule === d.rule).length;
  const considered = d.considered || [];
  more.innerHTML = `<summary>${compact ? `${says}<span class="rule-arrow" aria-hidden="true">▸</span>` : "The rule"}</summary>`
    + (rule ? `<p>${escapeHtml(statement)}</p>`
      + (statement !== rule.rationale ? `<p>${escapeHtml(rule.rationale)}</p>` : "")
      + `<p>Source: ${rule.sources.map((s) => escapeHtml(describeSource(s))).join("; ")}</p>` : "<p>Rule text unavailable.</p>")
    + (considered.length ? `${d.stage === "setup" ? "<p>Setups turned down</p>" : ""}<ul>${considered.map((c) => `<li>${escapeHtml(c.candidate)}: ${escapeHtml(c.rejected)}</li>`).join("")}</ul>` : "")
    + `<details class="rule-developers"><summary>for developers</summary><p class="rule">${escapeHtml(d.rule)}</p>`
    + `<p>Decision: ${escapeHtml(d.id)} · ${escapeHtml(STAGES[d.stage] || d.stage)}</p>`
    + (d.superseded_by ? `<p>replaced by ${escapeHtml(d.superseded_by)}</p>` : "")
    + (rule ? `<p>Applied in ${escapeHtml(rule.code)}</p>`
      + (rule.data ? `<p>Kept as data in ${rule.data.map(escapeHtml).join(", ")}</p>` : "") : "")
    + `<p>In this plan: ${uses} ${uses === 1 ? "decision" : "decisions"}</p></details>`;
  if (!compact) li.innerHTML = says;
  li.append(more);
  return li;
}

// Show current recorded tool choices, even without alternatives. Do not infer
// rejections from the library or treat cutting-data source labels as tool ids.
function toolChoice(op, decisions, tools) {
  const rows = toolChoiceRows(op, decisions);
  if (!rows.size) return null;
  const section = document.createElement("section");
  section.innerHTML = "<h3>Tool choice</h3>";
  const list = document.createElement("ul");
  list.className = "tool-choice";
  for (const [id, choice] of rows) {
    const tool = tools.find((t) => t.id === id);
    const size = [tool?.diameter != null ? `⌀${tool.diameter}` : null,
      tool?.flute_length != null ? `flutes ${tool.flute_length} mm` : null].filter(Boolean).join(", ");
    const line = document.createElement("li");
    line.innerHTML = `<span aria-label="${choice.chosen ? "Chosen" : "Rejected"}">${choice.chosen ? "✓" : "✗"}</span> <span>${escapeHtml(id)}${size ? ` <span class="tool-size">${escapeHtml(size)}</span>` : ""}</span> <span>${escapeHtml(choice.reason)}</span>`;
    list.append(line);
  }
  section.append(list);
  return section;
}

function whyList(ids, decisions, rules, label = "Why") {
  const found = ids.map((id) => decisions.get(id)).filter(Boolean);
  const box = document.createElement("details");
  box.className = "why";
  box.innerHTML = `<summary>${escapeHtml(label)} (${found.length} ${found.length === 1 ? "decision" : "decisions"})</summary>`;
  const list = document.createElement("ol");
  for (const d of found) list.append(decisionItem(d, rules));
  box.append(list);
  return box;
}

function facts(rows) {
  const dl = document.createElement("dl");
  dl.className = "plan-facts";
  for (const [k, v] of rows) {
    if (v == null || v === "") continue;
    dl.insertAdjacentHTML("beforeend", `<dt>${escapeHtml(k)}</dt><dd>${v}</dd>`);
  }
  return dl;
}

function describeTechnology(t) {
  if (!t) return null;
  const parts = [];
  if (t.spindle_rpm != null) parts.push(`${t.spindle_rpm} rpm`);
  if (t.feed_mm_min != null) parts.push(`feed ${t.feed_mm_min} mm/min`);
  if (t.plunge_mm_min != null) parts.push(`plunge ${t.plunge_mm_min}`);
  if (t.stepdown_mm != null) parts.push(`stepdown ${t.stepdown_mm} mm`);
  if (t.stepover_mm != null) parts.push(`stepover ${t.stepover_mm} mm`);
  const from = t.source === "tool" ? "the tool's own" : `the tool's data for group ${t.source.split(".")[1]}`;
  return `${escapeHtml(parts.join(", "))} <span class="tag">${escapeHtml(from)}</span>`;
}

async function buildPlan(m) {
  const host = $("plan-body");
  host.replaceChildren();
  $("plan-selected")?.remove();
  const plan = m.data.plan, rules = await loadRules();
  if (model !== m) return;  // another part was opened meanwhile
  const decisions = new Map((plan.decisions || []).map((d) => [d.id, d]));
  const head = (text) => host.insertAdjacentHTML("beforeend", `<h3>${escapeHtml(text)}</h3>`);
  const fact = (html) => host.insertAdjacentHTML("beforeend", `<p class="plan-fact">${html}</p>`);
  host.insertAdjacentHTML("beforeend", `<details class="plan-lead"><summary>A draft to check · how to read this ▸</summary><p>A draft to check, not a plan to run. What the planner decided, in the order it would be cut, and why. Every choice names the written rule it was made by. Select an operation to see its tool choice and decisions; open a Why line to read the rule and its source.</p></details>`);
  if (plan.workholding) {
    const block = document.createElement("section");
    block.className = "workholding";
    const title = document.createElement("h3");
    title.textContent = "Workholding";
    block.append(title);
    const w = plan.workholding;
    const note = document.createElement("p");
    note.className = "plan-fact";
    note.textContent = w.source === "rule"
      ? "Default rule's choice; alternatives are listed below. Select an available option to replan."
      : `Chosen by ${w.source}; select an available alternative to replan.`;
    if (!w.chosen) note.textContent = "No validated holding option is available. This plan needs a workholding decision.";
    const selected = w.candidates.find((c) => c.id === w.chosen);
    if (selected && !selected.finished) note.textContent += " The part will not come off finished: " + selected.reason + ".";
    block.append(note);
    for (const c of w.candidates) {
      const chosen = c.id === w.chosen;
      const row = document.createElement(c.available && !chosen ? "button" : "div");
      row.className = "workholding-option";
      const { label, summary } = workholdingText(c);
      row.textContent = `${chosen ? "✓" : c.available ? "○" : "✕"} ${label} — ${summary}${c.available && !chosen ? ` · ${c.comparison}` : ""}`;
      row.title = c.available ? [...c.risks, `Needs: ${c.shop_needs.join(", ")}`, ...(c.tools_needed || []).map((n) => `Needs: ${n.description}`)].join("\n") : `${c.label}: ${c.reason}`;
      if (c.available && !chosen) {
        row.type = "button";
        row.addEventListener("click", () => {
          if (model !== m || !openPart) return;
          count(`workholding-${c.id}`);
          run(openPart.name, openPart.bytes.slice(0), undefined, c.id);
        });
      }
      block.append(row);
    }
    host.prepend(block);
  }
  const material = plan.material || {};
  const from = { input: "the stock material input", override: "the tool library's override", pmi: "the part's PMI" }[material.source]
    || (material.override ? "the tool library's override" : material.specified ? "the part's PMI" : null);
  const materialLabel = `${material.used ? `${escapeHtml(material.used)} (from ${escapeHtml(from || "plan")})` : "material not given"}${material.iso513 ? ` · ISO 513 ${escapeHtml(material.iso513)}` : material.used ? " · no ISO 513 group" : ""}`;
  const materialWhy = (plan.decisions || []).filter((d) => /^requirement\.material\.(group|conflict)@/.test(d.rule) && !d.superseded_by).map((d) => d.id);
  const plural = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;
  fact(`${plural(plan.setups.length, "setup")} · ${plural(m.operations.size, "operation")} · ${plural(plan.skipped.length, "feature")} not cut · ${plural(plan.warnings.length, "warning")}`);
  m.planView = { rules, decisions, cards: new Map(), selected: null };
  for (const setup of plan.setups) {
    if (setup.before_setup) fact(escapeHtml(setup.before_setup.says));
    host.insertAdjacentHTML("beforeend", `<h3 class="plan-setup" title="${materialLabel}">${escapeHtml(setup.id)} setup <span>${materialLabel}</span></h3>`);
    if (setup.stock_note) fact(escapeHtml(setup.stock_note));
    setup.operations.forEach((op, n) => {
      const key = `${setup.id}-${n + 1}-${op.kind}`, o = m.operations.get(key);
      const warned = planWarnings(m).some((d) => op.because?.includes(d.id));
      const card = document.createElement("section");
      card.className = `plan-op${o?.time ? "" : " unused"}`;
      const headBtn = button("plan-op-head", `<span class="step">${n + 1}.</span><span class="swatch" style="background:${o?.color || UNPLANNED}"></span><span class="name">${escapeHtml(o?.name || op.kind)}</span><span class="op-meta">${escapeHtml(op.tool || "no tool")}</span><span class="op-time">${o?.time ? describeTime(o.time) : "not run"}</span><span class="op-warning">${warned ? "⚠" : ""}</span>`, key);
      headBtn.title = `${o?.name || op.kind} · ${setup.id} setup · ${op.tool || "no tool"}${warned ? " · warning" : ""}`;
      headBtn.setAttribute("aria-expanded", "false");
      headBtn.setAttribute("aria-controls", "plan-selected");
      card.append(headBtn);
      m.planView.cards.set(key, card);
      host.append(card);
    });
  }
  if (materialWhy.length) host.append(whyList(materialWhy, decisions, rules, "Material"));

  // What was refused by camlib, not cut, or needs a look: each with the rule behind it.
  const refused = (plan.decisions || []).filter((d) => d.rule.startsWith("execution.refused@") && d.outcome === "removed");
  if (refused.length) {
    head("Refused by camlib");
    for (const d of refused) {
      const note = document.createElement("div");
      note.className = "plan-note";
      note.innerHTML = `<span class="who">${escapeHtml(d.subject)}</span>: ${escapeHtml(d.says)}`;
      note.append(whyList([d.id], decisions, rules, "Rule"));
      host.append(note);
    }
  }
  if (plan.skipped.length) {
    head("Not cut");
    for (const s of plan.skipped) {
      const note = document.createElement("div");
      note.className = "plan-note skip";
      const f = m.features.get(s.feature);
      note.innerHTML = `<span class="who">${escapeHtml(f?.name || s.feature)}</span> <span class="tag">${escapeHtml(s.feature)}</span>: ${escapeHtml(s.reason)}`;
      if (s.decision) note.append(whyList([s.decision], decisions, rules, "Rule"));
      if (f) rowEvents(note, s.feature);
      host.append(note);
    }
  }
  if (plan.warnings.length) {
    head("Warnings");
    for (const d of planWarnings(m)) {
      const note = document.createElement("div");
      note.className = "plan-note";
      note.textContent = warningText(m, d);
      note.append(whyList([d.id], decisions, rules, "Rule"));
      linkWarning(note, m, d);
      host.append(note);
    }
  }

  updatePlanSelection();
  applyFocus(false);
}

// One compact detail node moves below its row on phones and beside the list on desktop.
const planPhone = matchMedia("(max-width: 700px)");
planPhone.addEventListener("change", () => updatePlanSelection());
function updatePlanSelection() {
  const m = model, view = m?.planView;
  if (!view) return;
  const featureOp = m.features.get(pinKey)?.operations[0];
  const current = (playing || time > 0) ? m.lines[currentLine()]?.op : null;
  const key = m.operations.has(pinKey) ? pinKey : featureOp || current || m.operations.keys().next().value;
  const o = m.operations.get(key);
  if (!o) return;
  let detail = $("plan-selected");
  if (!detail) {
    detail = document.createElement("div");
    detail.id = "plan-selected";
    detail.className = "plan-selected";
  }
  if (view.selected !== key || detail.dataset.operation !== key) {
    view.selected = key;
    detail.dataset.operation = key;
    detail.replaceChildren();
    const n = o.setup.operations.findIndex((op, i) => `${o.setup.id}-${i + 1}-${op.kind}` === key);
    detail.insertAdjacentHTML("beforeend", `<h2>${n + 1}. ${escapeHtml(o.name)} · ${escapeHtml(o.tool || "no tool")} · ${o.time ? describeTime(o.time) : "not run"}</h2>`);
    const tech = o.technology;
    const cutting = tech ? [tech.spindle_rpm != null ? `${tech.spindle_rpm} rpm` : null, tech.feed_mm_min != null ? `F${tech.feed_mm_min}` : null, tech.plunge_mm_min != null ? `plunge ${tech.plunge_mm_min}` : null, tech.stepdown_mm != null ? `↓${tech.stepdown_mm}` : null, tech.stepover_mm != null ? `↔${tech.stepover_mm}` : null].filter(Boolean).join(" · ") : "";
    detail.insertAdjacentHTML("beforeend", `<p class="plan-cutting" title="${escapeHtml(tech?.source || o.tool_note || "")}">${escapeHtml(o.tool || o.tool_note || "no tool")}${cutting ? ` · ${escapeHtml(cutting)}` : ""}</p>`);
    for (const d of planWarnings(m).filter((d) => o.because?.includes(d.id))) {
      const note = document.createElement("button");
      note.type = "button"; note.className = "operation-warning";
      note.textContent = `⚠ ${warningText(m, d, true)}`;
      linkWarning(note, m, d);
      detail.append(note);
    }
    const choice = toolChoice(o, view.decisions, m.data.tools);
    if (choice) detail.append(choice);
    detail.insertAdjacentHTML("beforeend", "<h3>Why</h3>");
    const list = document.createElement("ul");
    list.className = "compact-decisions";
    for (const d of folded((o.because || []).map((id) => view.decisions.get(id)).filter(Boolean))) {
      list.append(decisionItem(d, view.rules, true));
    }
    detail.append(list);
    const metadata = document.createElement("details");
    metadata.className = "operation-metadata";
    metadata.innerHTML = "<summary>Features, setup and ISO 14649 ▸</summary>";
    const setup = o.setup;
    const onMachine = (m.data.plan.decisions || []).find((d) => d.rule.startsWith("machine.for_setup@") && d.subject === setup.id);
    metadata.append(facts([
      ["Setup", `${escapeHtml(setup.id)}${m.data.programs.some((p) => p.setup === setup.id) ? "" : " · not run"}. ${onMachine ? escapeHtml(onMachine.says) + ". " : ""}${setupZero(setup)}`],
      ["Features", o.features?.length ? escapeHtml(o.features.map((id) => m.features.get(id)?.name || id).join(", ")) : "Whole part"],
      ["ISO 14649", o.iso14649 ? `${escapeHtml(o.iso14649.operation || "no operation")} on ${escapeHtml(o.iso14649.feature)}${o.iso14649.bottom_condition ? `, ${escapeHtml(o.iso14649.bottom_condition)}` : ""}${o.iso14649.exact ? "" : " · closest"}${o.iso14649.note ? ` · ${escapeHtml(o.iso14649.note)}` : ""}` : null],
      ["Cutting data", describeTechnology(tech)],
    ]));
    detail.append(metadata);
    for (const [id, card] of view.cards) {
      card.classList.toggle("is-selected", id === key);
      card.firstChild.setAttribute("aria-expanded", String(id === key));
    }
  }
  const parent = planPhone.matches ? view.cards.get(key) : $("plan-body").parentElement;
  if (detail.parentElement !== parent) parent.append(detail);
}

// Decisions that say the same by the same rule (one per hole, say), folded into one with a count.
function folded(ds) {
  const out = [];
  for (const d of ds) {
    const same = out.find((x) => x.rule === d.rule && x.says === d.says && !x.superseded_by && !d.superseded_by);
    if (same) same.times = (same.times || 1) + 1; else out.push({ ...d });
  }
  return out;
}

// The three steps above the panes, in numbers for this part.
async function showStory(m) {
  const rules = await loadRules();
  if (model !== m) return;
  const data = m.data, plan = data.plan;
  const count = (n, one, many = `${one}s`) => `${n.toLocaleString("en-GB")} ${n === 1 ? one : many}`;
  const families = new Map();
  for (const f of m.features.values()) families.set(f.family, (families.get(f.family) || 0) + 1);
  const named = [["holes", "hole"], ["slots", "slot"], ["pockets", "notch", "notches"], ["v_channels", "V-channel"], ["fillets", "edge round"]]
    .filter(([fam]) => families.get(fam)).map(([fam, one, many]) => count(families.get(fam), one, many));
  $("story-features").textContent = `Reads the solid's ${count(data.analysis.binding.face_count, "face")} and finds ${count(m.features.size, "feature")}${named.length ? `: ${named.join(", ")}` : ""}.`;
  const ops = plan.setups.flatMap((s) => s.operations);
  const tools = new Set(ops.map((o) => o.tool).filter(Boolean));
  const decisions = plan.decisions || [];
  $("story-plan").textContent = `Decides how to make it on the ${machines.find((m) => m.machine === data.library.machine).name}: ${count(plan.setups.length, "setup")}, ${count(ops.length, "operation")}, ${count(tools.size, "tool")}. ${count(decisions.length, "decision")}, each traced to one of ${rules.size || "its"} written rules.`;
  const checked = data.programs.filter((p) => p.material);
  const check = data.error ? "camlib could not run it." : checked.length ? "then cuts a virtual block and compares it with the part: no gouge found." : "but the finished stock could not be compared with the part.";
  $("story-toolpaths").textContent = data.error ? "camlib could not run the plan: see the message above." : `camlib turns the plan into ${count(m.lines.length, "toolpath move")}, ${check}`;
  $("story").hidden = false;
}

function savePlan() {
  if (!model) return;
  count("save-plan");
  const name = (model.data.name || "part").replace(/\.(step|stp)$/i, "");
  const blob = new Blob([JSON.stringify({ ...model.data.plan, library: model.data.library }, null, 1)], { type: "application/json" });
  const a = document.createElement("a");
  a.href = URL.createObjectURL(blob);
  a.download = `${name}-plan.json`;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}

// The camlib job for each setup: what camlib's own posts write G-code from.
const postButtons = new Map();
const premiseLabels = {
  setting_33_coordinate_system: "Setting 33", setting_15_h_and_t_code_agreement: "Setting 15",
  g92_coordinate_shift_mm: "G92 shift (mm)", setting_45_46_47_mirror_image_xyz: "Mirrors X/Y/Z",
  rotation_and_scaling_option: "Rotation/scaling option", rigid_tapping_option: "Rigid tapping option",
  optional_stop_switch_enabled: "Optional stop switch", traverse_feed_mm_min: "G1 traverse feed (mm/min)",
  setting_22_can_cycle_delta_z_mm: "Setting 22 (mm)", setting_52_g83_retract_above_r_mm: "Setting 52 (mm)",
  arc_line_chord_tolerance_mm: "Arc-to-line chord bound (mm)",
};
function premiseValue(value) {
  return value === null || value === undefined ? "undeclared" : typeof value === "boolean" ? value ? "on" : "off"
    : Array.isArray(value) ? value.map(premiseValue).join(" / ") : String(value).toUpperCase();
}
function postSettings(settings) {
  return { ...settings, ...Object.fromEntries(Object.entries(settings?.declared_premises || {}).map(([key, entry]) => [key, entry.value])) };
}
function controllerPremises(settings, overrides) {
  return Object.entries(settings?.declared_premises || {}).map(([key, entry]) => {
    const installed = overrides?.[key]?.installed ?? settings[key];
    const override = installed !== undefined && JSON.stringify(installed) !== JSON.stringify(entry.value)
      ? ` Declared ${premiseValue(entry.value)} overrides the installed library value ${premiseValue(installed)} for this program.` : "";
    return `${premiseLabels[key] || key}: ${premiseValue(entry.value)}. ${entry.reason}${override}`;
  });
}
function postChecks(pending, result) {
  const settings = postSettings(result?.controller_settings || pending.model.data.controller_settings);
  const shift = settings.g92_coordinate_shift_mm, mirrors = settings.setting_45_46_47_mirror_image_xyz;
  const summary = `Setting 33 ${premiseValue(settings.setting_33_coordinate_system)}, Setting 15 ${premiseValue(settings.setting_15_h_and_t_code_agreement)}, ${mirrors?.every((v) => v === false) ? "mirrors off" : `mirrors X/Y/Z ${premiseValue(mirrors)}`}, ${shift?.every((v) => v === 0) ? "no G92 shift" : `G92 shift ${premiseValue(shift)} mm`}, ${settings.rotation_and_scaling_option === false ? "no rotation/scaling" : `rotation/scaling ${premiseValue(settings.rotation_and_scaling_option)}`}`;
  const unchecked = result?.unchecked || ["scene", "stock_contact", "material"].filter((key) => {
    const value = pending.program.job.verification?.[key];
    return !value || Array.isArray(value) && !value.length;
  });
  const missing = unchecked.filter((key) => key !== "machine").map((key) => ({
    material: "camlib did not compare this setup's result with the part",
    scene: "camlib did not check this setup against the tools and vise scene",
    stock_contact: "camlib did not check cutting contact with stock",
  })[key] || `camlib did not check ${key.replaceAll("_", " ")}`);
  const tolerance = result?.gouge_tolerance_mm ?? pending.model.data.gouge_tolerance_mm;
  const criterion = !unchecked.includes("material") && Number.isFinite(tolerance) ? `, with material checked to ${tolerance} mm` : "";
  return `Assumes ${summary}; check against the control. Camlib ${result ? "decoded and checked" : "will decode and check"} the program against the plan and stock${unchecked.includes("scene") ? "" : ", tools and vise"}${criterion}, but not against a model of the Haas itself${missing.length ? `; ${missing.join("; ")}` : ""}.`;
}
function currentPost(pending) {
  return pending && pending.model === model && pending.job === job && pending.machine === machine.machine;
}
function invalidatePosts() {
  for (const pending of postButtons.values()) {
    pending.button.disabled = true;
    pending.active = false;
  }
}
function buildSaveButtons(m) {
  const host = $("save");
  host.replaceChildren();
  postButtons.clear();
  const stem = m.data.name.replace(/\.[^.]*$/, "");
  for (const program of m.data.programs) {
    const filename = `${stem}-${program.setup}-${m.data.library.machine}.camlib-job.json`;
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = m.data.programs.length > 1 ? `Save ${program.setup} job` : "Save camlib job";
    button.title = `Save ${filename}: the setup on the ${machines.find((machine) => machine.machine === m.data.library.machine).name} as a camlib job, for camlib's posts to write G-code from`;
    button.addEventListener("click", () => {
      count("save-job");
      const link = document.createElement("a");
      link.href = URL.createObjectURL(new Blob([JSON.stringify(program.job)], { type: "application/json" }));
      link.download = filename;
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 1000);
    });
    host.append(button);
    if (m.data.library.machine === "linuxcnc-vmc") continue;
    const nc = document.createElement("button");
    const pending = { button: nc, model: m, program, job, machine: m.data.library.machine, filename: `${stem}-${program.setup}-haas-vf2.nc`, active: false };
    nc.type = "button";
    nc.textContent = m.data.programs.length > 1 ? `Save ${program.setup} G-code` : "Save G-code";
    nc.disabled = m.data.library.machine !== "haas-vf2";
    nc.title = nc.disabled ? "Carvera G-code waits for a measured spindle-to-bed height." : postChecks(pending);
    nc.addEventListener("click", () => {
      if (nc.disabled || !currentPost(pending)) return;
      setPlaying(false);
      nc.disabled = true;
      pending.active = true;
      $("status").textContent = `Writing Haas G-code for the ${program.setup} setup…`;
      worker.postMessage({ id: pending.job, post: true, setup: program.setup });
    });
    postButtons.set(program.setup, pending);
    host.append(nc);
  }
}

function postRefusal(result, error) {
  if (error) return `step2cam could not save G-code: ${error}`;
  const statuses = result?.refused?.statuses || (result?.findings || []).map((f) => f.status);
  if (statuses.length && statuses.every((s) => s === "uncertain")) {
    const material = (result?.findings || []).filter((f) => f.status === "uncertain")
      .flatMap((f) => f.findings || []).find((f) => f.algorithm === "surface_material_v1" && f.gouge?.assessment === "possible_excess");
    const count = material?.sweep_proof?.unproven_moves, tolerance = material?.sweep_proof?.tolerance_mm;
    if (Number.isSafeInteger(count) && count > 0 && Number.isFinite(tolerance)) {
      return `camlib could not prove ${count} ${count === 1 ? "move stays" : "moves stay"} clear of the part (checked to ${tolerance} mm), so it refused to write this program.`;
    }
    return "camlib could not prove this setup stays clear of the part, so it refused to write this program.";
  }
  if (statuses.includes("violation")) return "camlib found a problem with this setup, so it refused to write this program.";
  return `${result?.refusal_source === "camlib" ? "camlib" : "step2cam"} refused G-code: ${result?.refused?.message || "No program was returned."}`;
}

function postedSetup(setup, result, error) {
  const pending = postButtons.get(setup);
  if (!currentPost(pending) || !pending.active) return;
  pending.active = false;
  const { button, filename } = pending;
  if (result?.controller_settings || result?.premises) {
    if (!pending.detail) {
      pending.detail = document.createElement("p");
      $("checks-detail").append(pending.detail);
    }
    const tolerance = result.gouge_tolerance_mm;
    const material = result.unchecked?.includes("material") ? "camlib did not compare this setup's result with the part."
      : Number.isFinite(tolerance) ? `Declared material gouge criterion: ${result.unchecked ? "checked to" : "tolerance"} ${tolerance} mm.` : "";
    pending.detail.textContent = `${setup} G-code premises: ${[material, ...controllerPremises(result.controller_settings, result.premise_overrides), ...(result.premises || [])].filter(Boolean).join(" ")}`;
  }
  if (error || !result?.released || !result.program) {
    const reason = postRefusal(result, error);
    button.disabled = true;
    button.title = reason;
    $("status").textContent = reason;
    return;
  }
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([result.program], { type: "text/plain" }));
  link.download = filename;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
  button.disabled = false;
  button.title = postChecks(pending, result);
  $("status").textContent = button.title;
}

function drawCode() {
  if (!model) return;
  const host = $("code"), rows = $("code-rows");
  const first = Math.max(0, Math.floor(host.scrollTop / ROW_HEIGHT) - 4);
  const count = Math.ceil(host.clientHeight / ROW_HEIGHT) + 8;
  rows.style.top = `${first * ROW_HEIGHT}px`;
  const key = activeFocus(), now = currentLine();
  const out = [];
  for (let i = first; i < Math.min(model.rows.length, first + count); i++) {
    const row = model.rows[i];
    if (row.head) {
      out.push(`<div class="code-head${row.part ? " part" : ""}" data-line="${row.line}" title="${escapeHtml(row.head)}">${escapeHtml(row.head)}</div>`);
      continue;
    }
    const line = model.lines[row.line];
    const lit = key && (line.feature === key || line.op === key);
    const cls = row.line === now ? "now" : lit ? "focus" : key ? "other" : "";
    out.push(`<div class="code-row ${cls}" data-line="${row.line}"><span class="n">${row.line + 1}</span><span>${coloured(line.text)}</span></div>`);
  }
  rows.innerHTML = out.join("");
}

function coloured(text) {
  return escapeHtml(text).replace(/\b([A-Z])(-?[\d.]+)/g, (word, letter) => {
    const kind = letter === "G" ? "w-g" : letter === "M" ? "w-m" : letter === "F" || letter === "S" ? "w-f" : letter === "T" || letter === "H" ? "w-t" : "w-c";
    return `<span class="${kind}">${word}</span>`;
  });
}

const MOVE_EXPLAINED = {
  rapid: "Rapid move through the air", cut: "Cut", plunge: "Feed down into the material", lead: "Lead into or out of the cut",
  link: "Link between cuts, at feed", retract: "Retract from the cut", tap: "Tap", shift: "Shift with the spindle stopped", thread: "Cut a thread",
};

// One of camlib's moves in words, for the panel under the list.
function explain(line) {
  const { move } = line;
  const shape = move.curve === "line" ? "in a straight line" : `along ${move.curve === "arc" ? "an arc" : "a helix"}`;
  const feed = move.feed ? ` at ${move.feed} mm/min` : "";
  const tool = line.tool ? `, ${line.tool.id}` : "";
  return `${MOVE_EXPLAINED[move.kind] || move.kind} ${shape} to ${xyz(move.points[move.points.length - 1])}${feed}${tool}`;
}

function drawExplain() {
  const host = $("code-explain");
  const n = hoveredLine ?? currentLine();
  const line = model?.lines[n];
  host.innerHTML = line ? `<code>${n + 1}: ${coloured(line.text)}</code><span>${escapeHtml(explain(line))}</span>` : "";
}

function scrollCodeTo(line) {
  const host = $("code");
  const y = (model.lines[line]?.row ?? 0) * ROW_HEIGHT;
  if (y < host.scrollTop + ROW_HEIGHT || y > host.scrollTop + host.clientHeight - 2 * ROW_HEIGHT) {
    host.scrollTop = Math.max(0, y - host.clientHeight / 3);
  }
}

// ------------------------------------------------------------------------------------------
// The links: focus and playhead
// ------------------------------------------------------------------------------------------

const activeFocus = () => focusKey || pinKey;

function currentSegment() {
  const s = model.segments;
  if (!s.length) return -1;
  let low = 0, high = s.length - 1;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (s[mid].end < time) low = mid + 1; else high = mid;
  }
  return low;
}

function currentLine() {
  const i = currentSegment();
  return i < 0 ? -1 : model.segments[i].line;
}

function setFocus(key) {
  if (focusKey === key) return;
  focusKey = key;
  applyFocus(true);
}

function setPin(key, scroll = true) {
  pinKey = key;
  focusKey = null;
  updatePlanSelection();
  applyFocus(scroll);
}

function linesOf(key) {
  return model.lines.filter((l) => l.feature === key || l.op === key);
}

function applyFocus(scroll) {
  if (!model) return;
  const key = activeFocus();
  for (const el of document.querySelectorAll("[data-key], [data-members]")) {
    const matches = (target) => target && (el.dataset.key === target || el.dataset.keyAlso === target
      || (el.dataset.members && JSON.parse(el.dataset.members).includes(target))
      || model.operations.get(target)?.features?.includes(el.dataset.key));
    const on = matches(key);
    el.classList.toggle("is-lit", Boolean(on));
    el.classList.toggle("is-pinned", Boolean(matches(pinKey)));
  }
  paintToolpaths();
  highlightCad();
  if (scroll) {
    // To what is in focus, or back to the playhead.
    const lines = key ? linesOf(key) : [];
    const target = lines.length ? lines[0].n : currentLine();
    if (target >= 0) scrollCodeTo(target);
  }
  drawCode();
  drawExplain();
  drawStatus();
}

// The left view lights what is in focus, or else the feature being cut.
let litCad = undefined;
function highlightCad() {
  if (!viewer?.ready || hoverInCad) return;  // the viewer is already lighting what is under the pointer
  let key = activeFocus();
  if (!key) {
    const i = currentSegment();
    key = i >= 0 && (playing || time > 0) ? model.segments[i].feature : null;
  }
  const feature = model.features.get(key);
  const operation = model.operations.get(key);
  const paths = feature ? [leafByFeature.get(key)]
    : operation?.features?.length ? [...new Set(operation.features.map((id) => leafByFeature.get(id)).filter(Boolean))]
    : operation && !operation.features ? [`/${ROOT}/Body`] : [];
  const identity = paths.join("|");
  if (identity === litCad) return;
  litCad = identity;
  viewer.clearSelection();
  viewer.handleTreeHover(paths.length === 1 ? paths[0] : null);
  if (paths.length > 1) {
    const highlight = viewer.rendered.nestedGroup.highlight;
    for (const path of paths) highlight.selectSolid(path, true);
    viewer.update(true, false);
  }
}

function drawStatus() {
  if (!model) return;
  const key = activeFocus();
  let text;
  if (right.turn?.status) {
    text = right.turn.status;
  } else if (key) {
    const lines = linesOf(key);
    const name = model.features.has(key) ? describeFeature(model.features.get(key)) : model.operations.get(key)?.name || key;
    text = lines.length ? `${name} · moves ${lines[0].n + 1}–${lines[lines.length - 1].n + 1}` : `${name} · no toolpath`;
  } else if (model.segments.length) {
    const s = model.segments[currentSegment()];
    const what = s.feature ? describeFeature(model.features.get(s.feature)) : model.operations.get(s.op)?.name || "";
    text = `${playing || time > 0 ? "Cutting" : "Ready"}: ${what} · move ${s.line + 1}/${model.lines.length} · ${describeTime(s.machining)}/${describeTime(model.machining)} est.`;
  } else {
    text = "No toolpaths for this part";
  }
  const note = clampingNote(right.turn?.noteSetup || right.setup);
  $("status").textContent = text + (note ? ` · ${note}` : "");
}

function describeFeature(f) {
  const r = f.record || {};
  if (f.family !== "holes") return f.name;
  return `⌀${trim(r.diameter)} hole${r.depth ? `, ${trim(r.depth)} deep` : ""}`;
}

function seek(t) {
  if (!model) return;
  time = Math.max(0, Math.min(model.total, t));
  drawPlayhead(false);
}

function drawPlayhead(animate = playing) {
  updatePlanSelection();
  $("scrub").value = model.total ? Math.round(time / model.total * 1000) : 0;
  for (const el of document.querySelectorAll(".segment")) {
    const f = Math.max(0, Math.min(1, (time - el.dataset.start) / el.dataset.span));
    el.firstChild.style.width = `${f * 100}%`;
  }
  const i = currentSegment();
  if (i < 0) { showSetup(model.data.plan.setups[0]); drawStatus(); return; }
  const s = model.segments[i];
  showSetup(s.setup, animate);
  const before = i ? model.segments[i - 1].end : 0;
  const f = s.end > before ? Math.max(0, Math.min(1, (time - before) / (s.end - before))) : 1;
  right.done.geometry.setDrawRange(0, 2 * i + 2);
  if (showStock) right.block?.update(time > 0 ? i : 0);
  // With the block drawn, paths already cut are shown by the block, not by their lines.
  right.future.geometry.setDrawRange(showStock && right.block && time > 0 ? 2 * i : 0, Infinity);
  const p = model.positions;
  const at = 6 * i;
  const tip = [0, 1, 2].map((k) => p[at + k] + (p[at + 3 + k] - p[at + k]) * f);
  right.tool.position.set(tip[0], tip[1], tip[2]);
  const up = new THREE.Vector3(...s.setup.rotation[2]);
  right.tool.quaternion.setFromUnitVectors(new THREE.Vector3(0, 0, 1), up);
  const radius = (s.tool?.diameter || 3) / 2;
  right.tool.scale.set(radius, radius, s.tool?.stickout || 30);
  right.tool.visible = !right.turn && time > 0 && time < model.total;
  const current = showCurrent && !activeFocus() && (playing || time > 0) ? s.op : null;
  if (current !== paintedOp || (current && !model.operations.get(current)?.features?.length && s.layer !== paintedLayer)) paintToolpaths();
  drawRight();
  scrollCodeTo(s.line);
  drawCode();
  drawExplain();
  highlightCad();
  drawStatus();
}

let lastFrame = 0;
function tick(now) {
  if (!playing) return;
  const dt = (now - lastFrame) / 1000;
  lastFrame = now;
  if (!right.turn) time = Math.min(model.total, time + dt * model.total / PLAYBACK_SECONDS);
  drawPlayhead();
  if (time >= model.total) { setPlaying(false); return; }
  requestAnimationFrame(tick);
}

function setPlaying(on) {
  playing = on && Boolean(model?.segments.length);
  if (!playing) finishSetupTurn();
  $("play").textContent = playing ? "Pause" : "Play";
  if (playing) {
    count("play");
    if (time >= model.total) time = 0;
    lastFrame = performance.now();
    requestAnimationFrame(tick);
  }
}

// ------------------------------------------------------------------------------------------
// Loading a part
// ------------------------------------------------------------------------------------------

function showBanner(text) {
  $("banner").hidden = !text;
  $("banner").textContent = text || "";
  $("banner").classList.remove("phone-banner-open");
  if (text) addPhoneBannerToggle();
}

function addPhoneBannerToggle() {
  const toggle = document.createElement("button");
  toggle.type = "button";
  toggle.className = "phone-only phone-banner-toggle";
  toggle.textContent = "⚠ " + $("banner").textContent;
  toggle.setAttribute("aria-expanded", "false");
  toggle.addEventListener("click", () => {
    const open = $("banner").classList.toggle("phone-banner-open");
    toggle.setAttribute("aria-expanded", String(open));
  });
  $("banner").prepend(toggle);
}

// The check's result in words: the headline, and what it cannot see behind a toggle.
function showChecks(data) {
  const host = $("checks");
  const programs = data.error ? [] : data.programs;
  host.hidden = !programs.length;
  host.open = false;
  if (!programs.length) return;
  const text = checkText(programs);
  $("checks-summary").innerHTML = text.headline;
  const compact = document.createElement("span");
  compact.className = "phone-only";
  compact.textContent = text.compact;
  $("checks-summary").append(compact);
  $("checks-detail").innerHTML = `<ul>${text.items.map((i) => `<li>${escapeHtml(i)}</li>`).join("")}</ul>`;
}

// Warning identity and links come from the trace, never from warning prose.
function linkWarning(el, m, d) {
  const key = warningOperations(m, d)[0]?.id || (d.features || []).find((id) => m.features.has(id));
  if (key) rowEvents(el, key);
}

async function showWarnings(m, notes) {
  const host = $("banner"), warned = planWarnings(m);
  host.replaceChildren();
  host.classList.remove("phone-banner-open");
  host.hidden = !warned.length && !notes.length && !m.data.error;
  if (m.data.error) {
    const error = document.createElement("div");
    error.textContent = `camlib could not run the plan: ${m.data.error}`;
    host.append(error);
  }
  for (const text of notes) {
    const line = document.createElement("div"); line.textContent = text; host.append(line);
  }
  if (!warned.length) {
    if (!host.hidden) addPhoneBannerToggle();
    return;
  }
  const rules = await loadRules();
  if (model !== m) return;
  const details = document.createElement("details"), summary = document.createElement("summary");
  details.className = "banner-warnings";
  const labels = [...new Set(warned.map((d) => rules.get(d.rule)?.warning_label || "plan needs checking"))];
  summary.textContent = `⚠ ${warned.length} ${warned.length === 1 ? "warning" : "warnings"}: ${labels.join(" · ")}`;
  details.append(summary);
  for (const d of warned) {
    const line = document.createElement("button");
    line.type = "button"; line.className = "banner-warning";
    line.textContent = warningText(m, d);
    linkWarning(line, m, d);
    details.append(line);
  }
  host.append(details);
}

function show(data) {
  setPlaying(false);
  focusKey = null; pinKey = null; time = 0; litCad = undefined;
  right.setup = null;
  right.camera.up.set(0, 0, 1);
  resetRightControls();
  model = buildModel(data);
  $("setup-sheet").disabled = false;
  const holes = [...model.features.values()].filter((f) => f.family === "holes").length;
  $("phone-name").textContent = data.name.replace(/\.(step|stp)$/i, "");
  $("meta").textContent = `${data.name} · ${data.analysis.binding.face_count} faces · ${holes} ${holes === 1 ? "hole" : "holes"} · ${data.plan.setups.length} ${data.plan.setups.length === 1 ? "setup" : "setups"} · ${model.lines.length} toolpath moves`;
  const notes = data.notice ? [data.notice] : [];
  const notCut = [...model.features.values()].filter((f) => f.notCut);
  if (notCut.length) {
    const names = [...new Set(notCut.map((f) => f.name.split(",")[0].toLowerCase()))].join(", ");
    notes.push(`Not cut to size: ${notCut.length} recognised ${notCut.length === 1 ? "feature" : "features"} (${names}) too narrow for the largest end mill. No smaller tool is planned for them.`);
  }
  notes.push(...data.log.filter((l) => /^note: .*no (drill|end mill)/.test(l)).map((l) => l.slice(6)));
  showWarnings(model, notes);
  showChecks(data);
  app.classList.add("has-part");
  showPart(model);
  showToolpaths(model);
  buildFeatureList(model);
  layoutPanes();
  buildTimeline(model);
  buildSaveButtons(model);
  buildPlan(model);
  showStory(model);
  $("phone-story").hidden = true;
  $("desktop-story").hidden = true;
  for (const step of document.querySelectorAll(".story-step")) step.removeAttribute("aria-expanded");
  $("code-spacer").style.height = `${model.rows.length * ROW_HEIGHT}px`;
  $("code").scrollTop = 0;
  paintToolpaths();
  resizeRight();
  drawPlayhead();
  applyFocus(false);
}

// specify-pmi, step2cam and camlib all run in this worker, in the visitor's browser.
const worker = new Worker("worker.js", { type: "module" });
let job = 0;
let openPart = null; // Keep an owned copy: postMessage transfers and detaches its input.
const machines = [
  { machine: "carvera", name: "Makera Carvera", file: "machines/carvera.json" },
  { machine: "haas-vf2", name: "Haas VF-2", file: "machines/haas-vf2.json" },
  { machine: "linuxcnc-vmc", name: "LinuxCNC mill (placeholder)", file: "machines/linuxcnc-vmc.json" },
];
let machine = machines[0];
try {
  const saved = localStorage.getItem("step2cam.machine");
  machine = machines.find((m) => m.machine === (saved === "benchmark-vmc" ? "linuxcnc-vmc" : saved)) || machine;
} catch { /* Keep the default when storage is unavailable. */ }
function markMachine() {
  for (const button of document.querySelectorAll("[data-machine]")) {
    button.setAttribute("aria-pressed", String(button.dataset.machine === machine.machine));
  }
}
markMachine();
// Read controller labels from the same libraries the worker plans with.
for (const entry of machines) {
  fetch(entry.file).then((response) => {
    if (!response.ok) throw new Error("Machine library unavailable");
    return response.json();
  }).then((library) => {
    const controller = library.machines?.[0]?.controller;
    const label = ({ haas_ngc: "Haas NGC", linuxcnc: "LinuxCNC", carvera: "Carvera" })[controller] || (controller ? controller.replaceAll("_", " ") : "none");
    document.querySelector(`[data-machine="${entry.machine}"] .tag`).textContent = label;
  }).catch(() => { /* Leave the unavailable label until the library can be loaded. */ });
}
for (const button of document.querySelectorAll("[data-machine]")) {
  button.addEventListener("click", () => {
    const next = machines.find((m) => m.machine === button.dataset.machine);
    if (!next || next === machine) return;
    machine = next;
    markMachine();
    try { localStorage.setItem("step2cam.machine", machine.machine); } catch { /* Keep working without storage. */ }
    count(`machine-${machine.machine}`);
    if (openPart) run(openPart.name, openPart.bytes.slice(0));
  });
}

// Whether what was typed is three sizes in mm, as run() reads them.
function stockSizes(text) {
  const sizes = text.replace(/mm/gi, " ").replace(/(\d),(?=\d)/g, "$1.").split(/[\s×xX*,;]+/).filter(Boolean).map(Number);
  return sizes.length === 3 && sizes.every((n) => Number.isFinite(n) && n > 0);
}
// The stock size: chosen when the part is planned, so a change plans the open part again.
$("stock-size").addEventListener("change", () => {
  const box = $("stock-size"), text = box.value.trim();
  box.setCustomValidity?.(text && !stockSizes(text) ? "Three sizes in mm, such as 110 × 70 × 20" : "");
  box.reportValidity?.();
  if (text && !stockSizes(text)) return;
  count("stock-size");
  if (openPart) run(openPart.name, openPart.bytes.slice(0), undefined, openPart.workholding);
});
// Whether what was typed is a layout of copies, as run() reads it: `1 × 4`, `2x3, 5 mm gap`, `2x3 gap 5`.
// The gap says `mm` or `gap`, so `1x4,5` is not read as a 5 mm gap.
function copiesLayout(text) {
  const m = /^\s*(\d+)\s*[×xX*]\s*(\d+)\s*(?:[,;]?\s*(?:gap\s*(\d+(?:[.,]\d+)?)\s*(?:mm)?|(\d+(?:[.,]\d+)?)\s*mm(?:\s*gap)?))?\s*$/i.exec(text);
  return !!m && Number(m[1]) * Number(m[2]) >= 2 && Number(m[1]) * Number(m[2]) <= 100 && Number(m[1]) >= 1 && Number(m[2]) >= 1;
}
// The copies: laid out when the part is planned, so a change plans the open part again.
$("copies")?.addEventListener("change", () => {
  const box = $("copies"), text = box.value.trim();
  box.setCustomValidity?.(text && !copiesLayout(text) ? "Rows × columns, 2 to 100 copies, then the gap in mm: such as 1 × 4, 6 mm gap" : "");
  box.reportValidity?.();
  if (text && !copiesLayout(text)) return;
  count("copies");
  if (openPart) run(openPart.name, openPart.bytes.slice(0), undefined, openPart.workholding);
});
// The sides, the vise and the grip, as run() reads them; each change plans the open part again.
const SIDES = ["top", "bottom", "front", "back", "left", "right"];
// Not the main side, and not all six.
function notMachinedSides(text) {
  const words = text.toLowerCase().split(/[\s,;]+/).filter((w) => w && w !== "and");
  return words.length && words.every((w) => SIDES.includes(w)) && new Set(words).size < SIDES.length && !words.includes($("main-side")?.value);
}
function viseSize(text) {
  const m = /^\s*(?:jaws?\s*)?(\d+(?:[.,]\d+)?)\s*[×xX*]\s*(\d+(?:[.,]\d+)?)\s*(?:mm)?\s*(?:jaws?)?\s*(?:[,;]?\s*(?:opens?|opening)\s*(?:to\s*)?(\d+(?:[.,]\d+)?)\s*(?:mm)?)?\s*$/i.exec(text);
  const size = (v) => (v === undefined ? undefined : Number(v.replace(",", ".")));
  return !!m && size(m[1]) > 0 && size(m[2]) > 0 && (m[3] === undefined || size(m[3]) > 0);
}
function gripText(text) {
  return /^\s*(?:across\s*)?([xy])\s*[,;]?\s*(\d+(?:\.\d+)?)\s*(?:mm)?\s*(?:deep|grip(?:ped)?)?\s*(?:[,;]?\s*(?:on\s*)?(\d+(?:\.\d+)?)\s*(?:mm)?\s*parallels?)?\s*$/i.test(text);
}
for (const [box, valid, message] of [
  ["not-machined", notMachinedSides, "Sides among top, bottom, front, back, left and right, not the main side and not all six: such as left, right"],
  ["vise", viseSize, "Jaw width × jaw height in mm, then how far it opens: such as 100 × 20 mm jaws, opens 150"],
  ["grip", gripText, "Across X or Y, the grip in mm, then any parallels: such as across Y, 6 mm deep, 10 mm parallels"],
  ["main-side", () => true, ""],
]) {
  $(box)?.addEventListener("change", () => {
    const input = $(box), text = String(input.value).trim();
    // The main side can make the sides not machined stated already contradict it.
    if (box === "main-side" && $("not-machined")) {
      const sides = $("not-machined"), stated = String(sides.value).trim();
      sides.setCustomValidity?.(stated && !notMachinedSides(stated) ? "Not the main side: it is the side the part is roughed from" : "");
      sides.reportValidity?.();
    }
    input.setCustomValidity?.(text && !valid(text) ? message : "");
    input.reportValidity?.();
    if (text && !valid(text)) return;
    count(box);
    if (openPart) run(openPart.name, openPart.bytes.slice(0), undefined, openPart.workholding);
  });
}
// The stock material: used over the part's PMI, so a change plans the open part again.
$("stock-material").addEventListener("change", () => {
  count("stock-material");
  // The same part again, keeping any workholding chosen for it.
  if (openPart) run(openPart.name, openPart.bytes.slice(0), undefined, openPart.workholding);
});

// Progress belongs to the current request; the worker can still be finishing an older one.
let busyTimer, busyStarted;
let busyFeatures = null, busySetups = null, busyOption = null;
let busyOptions = [], busyCounts = [], busyResults = [], busyStep = 0;
function stopBusy() {
  clearInterval(busyTimer);
  $("busy").hidden = true;
}
function showProgress(p) {
  if (p.stage === "features") busyFeatures = p.count;
  if (p.stage === "plan") busySetups = p.setups;
  if (["planning", "replanning", "option"].includes(p.stage)) busySetups = null;
  if (p.stage === "options") busyOptions = p.labels;
  if (p.stage === "option") busyOption = p.index - 1;
  const slot = busyOption ?? 0;
  const finalStep = 3 + (busyOptions.length || 1);
  const checking = p.stage === "checking" || p.stage === "operation_done";
  if (checking) busyCounts[slot] = { done: p.index - (p.stage === "checking" ? 1 : 0), total: p.total };
  if (p.stage === "plan") busyCounts[slot] = null; // a replan starts a fresh count
  if (p.stage === "option_result") busyResults[p.index - 1] = p;
  const stage = ({ engines: 0, recognising: 1, features: 2, options: 2,
    planning: busyOption === null ? 2 : 3 + slot, replanning: busyOption === null ? 2 : 3 + slot,
    option: 3 + slot, plan: 3 + slot, checking: 3 + slot, operation_done: 3 + slot,
    comparing: 3 + slot, stock: 3 + slot, summarising: 3 + slot, option_result: 3 + slot,
    choosing: finalStep, output: finalStep, zeros: finalStep, encoding: finalStep })[p.stage];
  if (stage === undefined) return;
  busyStep = stage;
  const labels = ["Loading engines", `Recognising features${busyFeatures === null ? "" : ` (${busyFeatures} found)`}`,
    `Planning setups and tools${busySetups === null ? "" : ` (${busySetups} setups)`}`,
    ...(busyOptions.length ? busyOptions.map((label, i) => `Option ${i + 1} · ${label}`) : ["Checking toolpaths"]),
    busyOptions.length ? "Choosing workholding and locating setup zeros" : "Locating setup zeros and preparing results"];
  const optionTitle = busyOption === null ? "Checking toolpaths" : `Checking workholding option ${slot + 1} of ${busyOptions.length}: ${busyOptions[slot]}`;
  const title = p.stage === "replanning" ? `${p.title || `Replanning without ${p.label}`}…`
    : checking ? `${optionTitle}${busyOption === null ? `: operation ${p.index} of ${p.total}` : ""}`
    : p.stage === "option" ? `Planning workholding option ${p.index} of ${p.total}: ${p.label}…`
    : p.stage === "comparing" ? "Comparing the finished stock with the model…"
    : p.stage === "stock" ? "Preparing stock for the next setup…"
    : p.stage === "summarising" ? "Preparing checked toolpaths…"
    : p.stage === "choosing" ? "Choosing workholding…"
    : p.stage === "zeros" ? "Locating setup zeros and positioning toolpaths…"
    : p.stage === "encoding" ? "Encoding results…"
    : p.stage === "output" ? "Preparing results…" : `${labels[stage]}…`;
  $("busy-title").textContent = title;
  const rows = labels.map((label, i) => {
    const row = document.createElement("li");
    const n = i - 3, result = busyResults[n], count = busyCounts[n];
    row.className = i < busyStep || result?.available ? "done" : i === busyStep ? "current" : "";
    let detail = count ? (count.done === count.total ? `${count.total} operations` : `${count.done} / ${count.total}`) : "";
    if (result?.available === false) {
      row.className = "";
      detail = `✗ not possible for this part: ${String(result.reason).slice(0, 120)}`;
    }
    row.textContent = label + (n >= 0 && i < finalStep && detail ? `　${detail}` : "");
    return row;
  });
  $("busy-stages").replaceChildren(...rows);
  const bar = $("busy-bar");
  bar.hidden = !checking;
  if (checking) { bar.max = p.total; bar.value = busyCounts[slot].done; }
  $("busy-detail").textContent = [busyOptions[slot], checking ? p.label : ""].filter(Boolean).join(" · ");
}

// own: a visitor's file (true) or a sample (false); left out when the same part is planned again
// for another machine, which keeps what is known about it.
function run(name, bytes, own, workholding) {
  const id = ++job;
  invalidatePosts();
  // The stock material belongs to a part: opening another clears what was entered for the last.
  // What is entered before the first part opens is kept for it.
  if (own !== undefined && openPart) {
    // The vise is the machine's, so it is kept.
    for (const box of ["stock-material", "stock-size", "copies", "main-side", "not-machined", "grip"]) if ($(box)) $(box).value = "";
    for (const box of ["stock-size", "copies", "not-machined", "grip"]) $(box)?.setCustomValidity?.("");
  }
  openPart = own === undefined ? { ...openPart, bytes: bytes.slice(0), workholding } : { name, bytes: bytes.slice(0), own, workholding };
  clearInterval(busyTimer);
  busyStarted = performance.now();
  busyFeatures = busySetups = busyOption = null;
  busyOptions = []; busyCounts = []; busyResults = []; busyStep = 0;
  $("busy-elapsed").textContent = "0 s";
  showProgress({ stage: "engines" });
  busyTimer = setInterval(() => {
    $("busy-elapsed").textContent = `${Math.floor((performance.now() - busyStarted) / 1000)} s`;
  }, 1000);
  $("busy").hidden = false;
  $("start").hidden = true;
  showBanner("");
  const material = String($("stock-material")?.value ?? "").trim() || undefined;
  // Three sizes in mm from what was typed (`110 × 70 × 20`, `110x70x20 mm`, `110, 70, 20`), or none;
  // a comma between digits is a decimal point (`110,5 × 70 × 20`).
  const sizes = String($("stock-size")?.value ?? "").replace(/mm/gi, " ").replace(/(\d),(?=\d)/g, "$1.").split(/[\s×xX*,;]+/).filter(Boolean).map(Number);
  const stock = sizes.length === 3 && sizes.every((n) => Number.isFinite(n) && n > 0) ? sizes : undefined;
  // Copies from one blank (`1 × 4`, `2x3, 5 mm gap`), or none; the gap is 6 mm if not given.
  const laid = /^\s*(\d+)\s*[×xX*]\s*(\d+)\s*(?:[,;]?\s*(?:gap\s*(\d+(?:[.,]\d+)?)\s*(?:mm)?|(\d+(?:[.,]\d+)?)\s*mm(?:\s*gap)?))?\s*$/i.exec(String($("copies")?.value ?? ""));
  const layout = laid && Number(laid[1]) >= 1 && Number(laid[2]) >= 1 && Number(laid[1]) * Number(laid[2]) >= 2 && Number(laid[1]) * Number(laid[2]) <= 100
    ? { copies: [Number(laid[1]), Number(laid[2])], gap_mm: (laid[3] ?? laid[4]) === undefined ? 6 : Number((laid[3] ?? laid[4]).replace(",", ".")) } : undefined;
  // The main side and the sides not machined (`left, right`), or none.
  const sides = ["top", "bottom", "front", "back", "left", "right"];
  const main = sides.includes($("main-side")?.value) ? $("main-side").value : undefined;
  const words = String($("not-machined")?.value ?? "").toLowerCase().split(/[\s,;]+/).filter((w) => w && w !== "and");
  const left = words.length && words.every((w) => sides.includes(w)) ? [...new Set(words)].filter((w) => w !== main) : [];
  const direction = main || left.length ? { ...(main ? { main } : {}), ...(left.length && left.length < 6 ? { not_machined: left } : {}) } : undefined;
  const number = (text) => (text === undefined ? undefined : Number(text.replace(",", ".")));
  // The vise's jaws and opening (`100 × 20 mm jaws, opens 150`), or the machine's own.
  const jaws = /^\s*(?:jaws?\s*)?(\d+(?:[.,]\d+)?)\s*[×xX*]\s*(\d+(?:[.,]\d+)?)\s*(?:mm)?\s*(?:jaws?)?\s*(?:[,;]?\s*(?:opens?|opening)\s*(?:to\s*)?(\d+(?:[.,]\d+)?)\s*(?:mm)?)?\s*$/i.exec(String($("vise")?.value ?? ""));
  const vise = jaws && number(jaws[1]) > 0 && number(jaws[2]) > 0
    ? { jaw_width_mm: number(jaws[1]), jaw_height_mm: number(jaws[2]), ...(number(jaws[3]) > 0 ? { max_jaw_opening_mm: number(jaws[3]) } : {}) } : undefined;
  // The main setup's grip (`across Y, 6 mm deep, 10 mm parallels`), or the planner's choice.
  const held = /^\s*(?:across\s*)?([xy])\s*[,;]?\s*(\d+(?:\.\d+)?)\s*(?:mm)?\s*(?:deep|grip(?:ped)?)?\s*(?:[,;]?\s*(?:on\s*)?(\d+(?:\.\d+)?)\s*(?:mm)?\s*parallels?)?\s*$/i.exec(String($("grip")?.value ?? ""));
  const grip = held && number(held[2]) > 0
    ? { axis: held[1].toLowerCase(), grip_height_mm: number(held[2]), ...(number(held[3]) > 0 ? { parallels_height_mm: number(held[3]) } : {}) } : undefined;
  worker.postMessage({ id, name, bytes, workholding, material, stock, layout, direction, vise, grip, library: { machine: machine.machine, file: machine.file } }, [bytes]);
}

worker.onmessage = ({ data: { id, data, error, progress, post, setup, result } }) => {
  if (id !== job) return;  // a newer file or machine was chosen meanwhile
  if (post) { postedSetup(setup, result, error); return; }
  if (progress) { showProgress(progress); return; }
  stopBusy();
  if (openPart.own && !openPart.counted) {
    openPart.counted = true;  // once per file, not again when the machine changes
    countOwnFile(data, error);
  }
  if (error) {
    console.error(error);
    showBanner(`Could not process that file: ${error}`);
    return;
  }
  show(data);
};
worker.onerror = (event) => {
  stopBusy();
  showBanner(`The worker stopped: ${event.message}`);
};

async function openFile(file) {
  count("open-step-file");
  run(file.name, await file.arrayBuffer(), true);
}

$("file").addEventListener("change", (event) => {
  if (event.target.files[0]) {
    closePhoneMenu();
    openFile(event.target.files[0]);
  }
  event.target.value = "";
});
const app = document.querySelector(".app");
window.addEventListener("dragover", (event) => { event.preventDefault(); app.classList.add("dragging"); });
window.addEventListener("dragleave", (event) => { if (!event.relatedTarget) app.classList.remove("dragging"); });
window.addEventListener("drop", (event) => {
  event.preventDefault();
  app.classList.remove("dragging");
  if (event.dataTransfer.files[0]) openFile(event.dataTransfer.files[0]);
});
$("play").addEventListener("click", () => setPlaying(!playing));
$("scrub").addEventListener("input", (event) => { setPlaying(false); seek(event.target.value / 1000 * model.total); });
$("code").addEventListener("scroll", () => requestAnimationFrame(drawCode));
$("code").addEventListener("click", (event) => {
  const row = event.target.closest("[data-line]");
  if (!row) return;
  const line = model.lines[Number(row.dataset.line)];
  if (line.last >= line.first) { setPlaying(false); seek(model.segments[line.last].end); }
  if (model.operations.has(line.op)) setPin(line.op, false);
});
$("code").addEventListener("pointermove", (event) => {
  const row = event.target.closest("[data-line]");
  const line = row && model.lines[Number(row.dataset.line)];
  hoveredLine = line ? line.n : null;
  drawExplain();
  setFocusQuiet(line ? line.feature || line.op : null);
});
$("code").addEventListener("pointerleave", () => {
  hoveredLine = null;
  drawExplain();
  setFocusQuiet(null);
});
const stockOn = (on) => {
  showStock = on;
  if (right.block) right.block.mesh.visible = on;
  if (on && model) drawPlayhead();
};
for (const [id, set] of [["show-rapids", (on) => { showRapids = on; }], ["show-current", (on) => { showCurrent = on; }], ["show-stock", stockOn]]) {
  $(id).addEventListener("click", () => {
    const on = $(id).getAttribute("aria-pressed") !== "true";
    $(id).setAttribute("aria-pressed", String(on));
    set(on);
    paintToolpaths();
  });
}
for (const b of document.querySelectorAll("[data-view]")) {
  b.addEventListener("click", () => viewer?.presetCamera(b.dataset.view, fitZoom(model)));
}

// Hovering the code must not scroll the code away from under the pointer.
function setFocusQuiet(key) {
  if (focusKey === key) return;
  focusKey = key;
  applyFocus(false);
}

// Phones keep their existing single-pane layout. Desktop shares two views above one list panel.
const PANES = ["features", "plan", "toolpaths"];
let expanded = null;
// Move the existing controls and views, preserving handlers, state and desktop positions.
const phone = window.matchMedia("(max-width: 700px)");
const cameraButtons = document.querySelector("header > .views");
const partView = $("cad").parentElement;
const phoneMoves = new Map();
function placePhone(el, destination) {
  if (!phoneMoves.has(el)) {
    const anchor = document.createComment("desktop position");
    el.before(anchor);
    phoneMoves.set(el, anchor);
  }
  destination.append(el);
}
function closePhoneMenu() {
  $("phone-menu").close();
  $("phone-menu-button").setAttribute("aria-expanded", "false");
}
$("phone-menu-button").addEventListener("click", () => {
  $("phone-menu").showModal();
  $("phone-menu-button").setAttribute("aria-expanded", "true");
});
$("phone-menu-close").addEventListener("click", closePhoneMenu);
$("phone-menu").addEventListener("close", () => $("phone-menu-button").setAttribute("aria-expanded", "false"));
$("phone-menu-content").addEventListener("click", (event) => {
  if (event.target.closest("button")) closePhoneMenu();
});
$("phone-menu").addEventListener("click", (event) => {
  if (event.target === $("phone-menu")) closePhoneMenu();
});
for (const tab of document.querySelectorAll("[data-tab]")) {
  tab.addEventListener("click", () => { countOnce(`tab-${tab.dataset.tab}`); expandPane(tab.dataset.tab); });
  tab.addEventListener("keydown", (event) => {
    const index = PANES.indexOf(tab.dataset.tab);
    const next = event.key === "ArrowRight" ? (index + 1) % 3 : event.key === "ArrowLeft" ? (index + 2) % 3 : event.key === "Home" ? 0 : event.key === "End" ? 2 : null;
    if (next === null) return;
    event.preventDefault();
    document.querySelector(`[data-tab="${PANES[next]}"]`).focus();
    expandPane(PANES[next]);
  });
}
function layoutPhone(open) {
  if (phone.matches) {
    for (const el of [...document.querySelectorAll("header > .views, header > label.open")]) {
      if (el !== cameraButtons) placePhone(el, $("phone-menu-content"));
    }
    placePhone($("plan-save"), $("phone-menu-content"));
    placePhone($("setup-sheet"), $("phone-menu-content"));
    placePhone(document.querySelector(".about"), $("phone-menu-content"));
    placePhone($("meta"), $("phone-meta"));
    placePhone($("banner"), $("phone-alerts"));
    placePhone($("checks"), $("phone-alerts"));
    // The part stays above Part and Plan; Make uses the linked toolpath camera.
    const view = open === "toolpaths" ? $("gcode-view") : partView;
    for (const el of [partView, $("gcode-view")]) {
      if (el !== view && phoneMoves.has(el)) phoneMoves.get(el).after(el);
    }
    placePhone(view, $("phone-view"));
    placePhone(cameraButtons, $("phone-view"));
    for (const pane of document.querySelectorAll(".pane")) {
      pane.id = "pane-" + pane.dataset.pane;
      pane.setAttribute("role", "tabpanel");
      pane.setAttribute("aria-labelledby", "tab-" + pane.dataset.pane);
    }
    for (const tab of document.querySelectorAll("[data-tab]")) {
      const selected = tab.dataset.tab === open;
      tab.setAttribute("aria-selected", String(selected));
      tab.tabIndex = selected ? 0 : -1;
    }
  } else {
    closePhoneMenu();
    for (const [el, anchor] of phoneMoves) anchor.after(el);
    for (const pane of document.querySelectorAll(".pane")) {
      pane.removeAttribute("role");
      pane.removeAttribute("aria-labelledby");
    }
    for (const step of document.querySelectorAll(".story-step")) step.removeAttribute("aria-expanded");
  }
}
// Separate anchors let desktop controls return before the unchanged phone mover runs.
const desktopMoves = new Map();
const desktopPanels = [$("features"), document.querySelector(".plan-pane"), document.querySelector(".code-panel")];
desktopPanels[1].id = "desktop-plan";
desktopPanels[2].id = "desktop-moves";
let desktopTab = "features";
let panelShare = 40;
// Opening a detail in a list (a Why rule or its developer details) brings it into view: the
// lists are short scrolling panels, and it would otherwise open below their visible edge.
document.addEventListener("toggle", (event) => {
  const opened = event.target;
  if (opened instanceof HTMLDetailsElement && opened.open && opened.closest(".panes")) {
    countOnce("read-why");
    opened.scrollIntoView({ block: "nearest" });
  }
}, true);
let panelBeforeExpand = null;
try {
  const saved = Number(localStorage.getItem("step2cam.desktop-panel-percent"));
  if (Number.isFinite(saved) && saved >= 20 && saved <= 70) panelShare = saved;
} catch { /* Storage may be disabled. */ }
function setPanelShare(value, remember = true) {
  panelShare = Math.max(20, Math.min(70, value));
  const panes = document.querySelector(".panes");
  panes.style.setProperty("--panel-share", `${panelShare}fr`);
  panes.style.setProperty("--view-share", `${100 - panelShare}fr`);
  $("desktop-splitter").setAttribute("aria-valuenow", String(Math.round(panelShare)));
  $("desktop-splitter").setAttribute("aria-valuetext", `${Math.round(panelShare)}% lists`);
  if (remember) {
    try { localStorage.setItem("step2cam.desktop-panel-percent", String(panelShare)); } catch { /* Keep working without storage. */ }
  }
}
function moveDesktop(el, destination) {
  if (!desktopMoves.has(el)) {
    const anchor = document.createComment("original desktop position");
    el.before(anchor);
    desktopMoves.set(el, anchor);
  }
  if (el.parentElement !== destination) destination.append(el);
}
function layoutDesktop() {
  for (const el of [...document.querySelectorAll("header > .views, header > label.open")]) {
    if (el !== cameraButtons) moveDesktop(el, $("desktop-menu-content"));
  }
  moveDesktop($("plan-save"), $("desktop-menu-content"));
  moveDesktop($("setup-sheet"), $("desktop-menu-content"));
  moveDesktop(document.querySelector(".about"), $("desktop-menu-content"));
  for (const id of ["banner", "checks", "story"]) moveDesktop($(id), $("desktop-status"));
  const panes = document.querySelector(".panes");
  panes.dataset.desktopTab = desktopTab;
  for (const tab of document.querySelectorAll('[role="tab"][data-desktop-tab]')) {
    const selected = tab.dataset.desktopTab === desktopTab;
    tab.setAttribute("aria-selected", String(selected));
    tab.tabIndex = selected ? 0 : -1;
  }
  desktopPanels.forEach((panel, i) => {
    panel.setAttribute("role", "tabpanel");
    panel.setAttribute("aria-labelledby", "desktop-tab-" + PANES[i]);
    panel.tabIndex = 0;
  });
  for (const step of document.querySelectorAll(".story-step")) {
    step.setAttribute("aria-pressed", String(step.dataset.pane === desktopTab));
    step.setAttribute("aria-expanded", String(!$("desktop-story").hidden && step.dataset.pane === $("desktop-story").dataset.pane));
  }
  setPanelShare(panelShare, false);
}
for (const tab of document.querySelectorAll('[role="tab"][data-desktop-tab]')) {
  tab.addEventListener("click", () => { countOnce(`tab-${tab.dataset.desktopTab}`); expandPane(tab.dataset.desktopTab); });
  tab.addEventListener("keydown", (event) => {
    const index = PANES.indexOf(tab.dataset.desktopTab);
    const next = event.key === "ArrowRight" ? (index + 1) % 3 : event.key === "ArrowLeft" ? (index + 2) % 3 : event.key === "Home" ? 0 : event.key === "End" ? 2 : null;
    if (next === null) return;
    event.preventDefault();
    expandPane(PANES[next]);
    document.querySelector(`[role="tab"][data-desktop-tab="${PANES[next]}"]`).focus();
  });
}
function toggleDesktopExpand() {
  if (panelBeforeExpand === null) {
    panelBeforeExpand = panelShare;
    setPanelShare(70, false);
  } else {
    setPanelShare(panelBeforeExpand);
    panelBeforeExpand = null;
  }
  $("desktop-expand").textContent = panelBeforeExpand === null ? "Expand" : "Restore";
  $("desktop-expand").setAttribute("aria-pressed", String(panelBeforeExpand !== null));
}
$("desktop-expand").addEventListener("click", toggleDesktopExpand);
const splitter = $("desktop-splitter");
let splitPointer = null;
function dragPanel(event) {
  const box = document.querySelector(".panes").getBoundingClientRect();
  // The tabs and handle occupy 46px; the remaining space is shared by views and lists.
  const available = box.height - 46;
  if (available <= 0) return;
  setPanelShare((box.bottom - event.clientY - 41) / available * 100);
}
splitter.addEventListener("pointerdown", (event) => {
  if (phone.matches || event.button !== 0) return;
  event.preventDefault();
  splitter.focus();
  splitPointer = event.pointerId;
  splitter.setPointerCapture(splitPointer);
});
splitter.addEventListener("pointermove", (event) => {
  if (event.pointerId === splitPointer) dragPanel(event);
});
for (const name of ["pointerup", "pointercancel", "lostpointercapture"]) {
  splitter.addEventListener(name, () => { splitPointer = null; });
}
splitter.addEventListener("keydown", (event) => {
  if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
  event.preventDefault();
  setPanelShare(panelShare + (event.key === "ArrowUp" ? 2 : -2));
});
$("desktop-menu-content").addEventListener("click", (event) => {
  if (event.target.closest("button")) $("desktop-menu").open = false;
});
function layoutPanes() {
  const panes = document.querySelector(".panes");
  if (!phone.matches) {
    panes.classList.remove("single");
    panes.style.gridTemplateColumns = "";
    for (const pane of document.querySelectorAll(".pane")) pane.classList.remove("shrunk");
    layoutPhone(desktopTab);
    layoutDesktop();
    return;
  }
  for (const [el, anchor] of desktopMoves) anchor.after(el);
  for (const panel of desktopPanels) {
    panel.removeAttribute("role");
    panel.removeAttribute("aria-labelledby");
    panel.removeAttribute("tabindex");
  }
  $("desktop-menu").open = false;
  $("desktop-story").hidden = true;
  const single = true;
  const open = expanded || "features";
  panes.classList.toggle("single", single);
  panes.style.gridTemplateColumns = open ? PANES.map((p) => (p === open ? "minmax(0, 1fr)" : "44px")).join(" ") : "";
  for (const pane of document.querySelectorAll(".pane")) pane.classList.toggle("shrunk", Boolean(open) && pane.dataset.pane !== open);
  for (const b of document.querySelectorAll(".pane-size[data-pane]")) {
    const on = b.dataset.pane === expanded;
    b.setAttribute("aria-pressed", String(on));
    b.textContent = on ? "Restore" : "Expand";
  }
  for (const b of document.querySelectorAll(".story-step")) b.setAttribute("aria-pressed", String(b.dataset.pane === open));
  layoutPhone(open || "features");
}
function expandPane(name) {
  if (!phone.matches) {
    desktopTab = name || "features";
    layoutDesktop();
    return;
  }
  expanded = name;
  layoutPanes();
}
for (const b of document.querySelectorAll(".pane-size[data-pane]")) {
  b.addEventListener("click", () => expandPane(expanded === b.dataset.pane ? null : b.dataset.pane));
}
for (const b of document.querySelectorAll(".pane-rail, .story-step")) {
  b.addEventListener("click", () => {
    expandPane(b.dataset.pane);
    if (!phone.matches && b.classList.contains("story-step")) {
      const sentence = $("story-" + b.dataset.pane).textContent;
      const hide = !$("desktop-story").hidden && $("desktop-story").dataset.pane === b.dataset.pane;
      $("desktop-story").textContent = sentence;
      $("desktop-story").dataset.pane = b.dataset.pane;
      $("desktop-story").hidden = hide;
      layoutDesktop();
    }
    if (phone.matches && b.classList.contains("story-step")) {
      const sentence = $("story-" + b.dataset.pane).textContent;
      const hide = !$("phone-story").hidden && $("phone-story").textContent === sentence;
      $("phone-story").textContent = sentence;
      $("phone-story").hidden = hide;
      for (const step of document.querySelectorAll(".story-step")) step.setAttribute("aria-expanded", String(step === b && !hide));
    }
  });
}
window.addEventListener("resize", layoutPanes);
window.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && !phone.matches) {
    $("desktop-menu").open = false;
    $("desktop-story").hidden = true;
    $("checks").open = false;
    for (const details of $("banner").querySelectorAll("details")) details.open = false;
    $("banner").classList.remove("phone-banner-open");
    $("banner").querySelector(".phone-banner-toggle")?.setAttribute("aria-expanded", "false");
    if (panelBeforeExpand !== null) toggleDesktopExpand();
    layoutDesktop();
  }
});
layoutPanes();

// Either view can change size on its own now, so both are watched. A hidden one is left alone.
const resized = new ResizeObserver(() => {
  if (!viewer?.ready) return;
  const box = $("cad").parentElement.getBoundingClientRect();
  if (box.width > 0 && box.height > 0) {
    viewer.resizeCadView(Math.floor(box.width), 0, Math.floor(box.height), true);
    fitCadMarker(box.width);
  }
  const view = $("gcode-view").getBoundingClientRect();
  if (view.width > 0 && view.height > 0) resizeRight();
});
resized.observe($("gcode-view"));
resized.observe($("cad").parentElement);
// The list of moves draws only the rows in view, so it redraws when its box changes (a pane opening).
new ResizeObserver(() => drawCode()).observe($("code"));

$("plan-save").addEventListener("click", savePlan);
$("setup-sheet").addEventListener("click", async () => {
  if (!model) return;
  const m = model, button = $("setup-sheet");
  button.disabled = true;
  $("status").textContent = "Generating setup sheet PDF…";
  try {
    const [rules, library, { downloadReportPdf }] = await Promise.all([
      loadRules(), fetch(m.data.library.file).then((r) => { if (!r.ok) throw new Error("machine library unavailable"); return r.json(); }),
      import("./report-pdf.js"),
    ]);
    const report = reportDocument(m.data, { rules, library, operations: m.operations, features: m.features, estimatedSeconds: m.machining });
    const name = (m.data.name || "part").replace(/\.(step|stp)$/i, "");
    await downloadReportPdf(report, `${name}-setup-sheet.pdf`);
    count("setup-sheet");
    $("status").textContent = "Setup sheet PDF downloaded.";
  } catch (error) {
    // A fixed category prevents URLs, file names or user data reaching analytics.
    const reason = error.name === "TimeoutError" ? "download timed out" : "PDF generation unavailable";
    $("status").textContent = `Could not create setup sheet PDF: ${reason}. Please try again.`;
    count(`setup-sheet failed: ${reason}`);
  } finally { button.disabled = !model; }
});

initRight();
initCadLinks();
countReturn();
// Nothing is loaded until the visitor opens a file or picks a sample.
for (const b of document.querySelectorAll("[data-sample]")) {
  b.addEventListener("click", async () => {
    const name = b.dataset.sample;
    count(name === "plate.step" ? "sample-simple-plate" : "sample-complex-plate");
    try {
      const response = await fetch(name);
      if (!response.ok) throw new Error(`${response.status} ${response.statusText}`);
      run(name, await response.arrayBuffer(), false);
    } catch (error) {
      showBanner(`Could not load the sample ${name}: ${error.message}`);
    }
  });
}
