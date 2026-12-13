//! The camlib adapter: a plan whose operations name their tools (`capp::finish`) + the tool
//! library -> camlib jobs, how each tool cuts and how deep. A job is camlib's manifest, plain
//! JSON, one per setup.
use capp::model::{self, Cut, Operation, Plan, Point2, Setup, Vertex};
use capp::plan::{PLAN_FORMAT, r, show};
use capp::resources::{Settings, TIP_CLEARANCE, DRILLING_TOLERANCE, EXIT_MARGIN, DEFAULT_DRILL_FLUTES, DEFAULT_FLUTES, DEFAULT_TOOL_MATERIAL, drill_tip_length, id, num, tap_through_travel};
use capp::trace::cite;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// Twice a triangle's area (mm²) at or below which camlib's surface mesh calls it degenerate, at
/// the tolerance of 1e-5 mm that the job gives it.
const NO_AREA: f64 = 1e-10;
/// The flat-area region is the part's shadow offset by the cutter, and that offset leaves specks of a few
/// microns where fillets meet. camlib drops a speck below the area its tolerance sets and now refuses one above
/// it, so this is coarser than the drilling tolerance.
const FLATS_TOLERANCE: f64 = 5e-4;
/// Thread milling passes, unless the tool says otherwise: the thread depth in two radial steps,
/// then one spring pass at full depth.
const RADIAL_PASSES: u64 = 2;
const SPRING_PASSES: u64 = 1;
/// How much work camlib may spend comparing the stock with the part, its most. A check that runs out refuses
/// the program. camlib's default runs out on the fine grid a thread mill needs.
const COMPARISON_BUDGET: u64 = 1_000_000_000;
const COMPARISON_NODES: u64 = 10_000_000;
/// camlib's most: a gouge should get a location even among the cells of material left.
const COMPARISON_FINDINGS: usize = 4096;

/// camlib proves a thread mill's neck clear of the hole wall beside the groove from its stock
/// grid: a cell up to its diagonal away can still count as wall. The grid is made fine enough for
/// both the cutter entry and neck clearances, with this much in hand...
const THREAD_CELL_SAFETY: f64 = 1.25;
/// ...but no finer than a stock grid of this many cells.
const MAX_STOCK_CELLS: f64 = 16_000_000.;
/// The ramp of a helix entry, in degrees (`process.entry.helix`).
const ENTRY_ANGLE_DEG: f64 = 3.;
/// How far past one cutter radius from the stock a roughing tool centre may go
/// (`process.roughing.region`): enough for camlib to prove a link beside the stock clear of it
/// from its stock grid, so it runs at the cutting feed, not the entry feed. Measured on
/// tall-wall-pocket with the Carvera library, 0.1 mm left 30,317 s of links at the entry feed.
const REGION_AIR_MM: f64 = 1.0;

/// The tool's flute count and material from the library, or the stated defaults where it gives
/// none (`capp::resources::DEFAULT_FLUTES`).
fn flutes_and_material(spec: &Value) -> (u64, &str) {
    let drill = spec["type"] == "drill" || spec["type"] == "spot_drill";
    let flutes = spec["flutes"].as_u64().unwrap_or(if drill { DEFAULT_DRILL_FLUTES } else { DEFAULT_FLUTES });
    (flutes, spec["material"].as_str().unwrap_or(DEFAULT_TOOL_MATERIAL))
}

fn assembly(spec: &Value) -> Result<Value, String> {
    let name = id(spec);
    let (diameter, stickout) = (num(spec, "diameter")?, num(spec, "stickout")?);
    let gauge = stickout + num(spec, "holder_length")?;
    let radius = num(spec, "holder_diameter")? / 2.;
    let drill = spec["type"] == "drill" || spec["type"] == "spot_drill";
    let (flutes, material) = flutes_and_material(spec);
    if spec["type"] == "thread_mill" {
        return Ok(json!({
            "id": name,
            "cutter": {
                "id": name, "name": name, "shape": {"kind": "flat"}, "diameter_mm": diameter,
                "cutting_length_mm": num(spec, "tooth_height")?, "overall_length_mm": num(spec, "overall_length")?,
                "shank_diameter_mm": spec.get("shank_diameter").and_then(Value::as_f64).unwrap_or(diameter),
                "flutes": flutes, "center_cutting": false, "material": material,
                "neck": {"diameter_mm": num(spec, "neck_diameter")?, "length_mm": num(spec, "neck_length")?},
            },
            "stickout_mm": stickout,
            "gauge_length_mm": gauge,
            "holders": [{"z_min_mm": stickout, "z_max_mm": gauge, "radius_min_mm": radius, "radius_max_mm": radius}],
        }));
    }
    if spec["type"] == "chamfer_mill" {
        let angle = num(spec, "angle")?.to_radians();
        let tip = num(spec, "tip_diameter")?;
        let flute_length = num(spec, "flute_length")?;
        let cone_height = (diameter / 2. - tip / 2.) / (angle / 2.).tan();
        // Match camlib's cone calculation when nominal equality differs only by
        // floating-point roundoff. Keep genuinely short flutes for camlib to reject.
        let tolerance = 16. * f64::EPSILON * flute_length.abs().max(1.);
        let cutting_length = if cone_height.is_finite() && (cone_height - flute_length).abs() <= tolerance {
            flute_length.max(cone_height)
        } else {
            flute_length
        };
        return Ok(json!({
            "id": name,
            "cutter": {
                "id": name, "name": name,
                "shape": {"kind": "chamfer", "included_angle_rad": angle, "tip_diameter_mm": tip},
                "diameter_mm": diameter, "cutting_length_mm": cutting_length, "overall_length_mm": num(spec, "overall_length")?,
                "shank_diameter_mm": spec.get("shank_diameter").and_then(Value::as_f64).unwrap_or(diameter),
                "flutes": flutes, "center_cutting": true, "material": material, "neck": null,
            },
            "stickout_mm": stickout,
            "gauge_length_mm": gauge,
            "holders": [{"z_min_mm": stickout, "z_max_mm": gauge, "radius_min_mm": radius, "radius_max_mm": radius}],
        }));
    }
    let tap = spec["type"] == "tap";
    let cutter_diameter = if tap { capp::reference::tap_drill(diameter, num(spec, "pitch")?, spec["tap_type"] == "form").ok_or("no tap drill reference")? } else { diameter };
    let shape = if drill {
        json!({"kind": "drill", "point_angle_rad": num(spec, "point_angle")?.to_radians()})
    } else {
        json!({"kind": "flat"})
    };
    Ok(json!({
        "id": name,
        "cutter": {
            "id": name, "name": name, "shape": shape, "diameter_mm": cutter_diameter,
            "cutting_length_mm": num(spec, if tap { "thread_length" } else { "flute_length" })?, "overall_length_mm": num(spec, "overall_length")?,
            "shank_diameter_mm": spec.get("shank_diameter").and_then(Value::as_f64).unwrap_or(diameter),
            "flutes": flutes, "center_cutting": true, "material": material, "neck": null,
        },
        "stickout_mm": stickout,
        "gauge_length_mm": gauge,
        "holders": [{"z_min_mm": stickout, "z_max_mm": gauge, "radius_min_mm": radius, "radius_max_mm": radius}],
    }))
}

/// The tool as this operation cuts with it: its own fields, with the cutting data capp chose for
/// the operation (`technology`: feed, speed, plunge, stepdown, stepover) in their place.
fn cutting_data(tool: &Value, technology: Technology) -> Value {
    let mut out = tool.clone();
    for (key, value) in technology.into_iter().flatten() {
        if key != "source" && key != "calculated" {
            out[key.as_str()] = value.clone();
        }
    }
    out
}

/// The cutting data every operation carries.
fn cutting(op: &mut Value, spec: &Value, plunge: bool) -> Result<(), String> {
    let number = spec["number"].clone();
    op["feed_mm_min"] = json!(num(spec, "feed_mm_min")?);
    op["tolerance_mm"] = json!(DRILLING_TOLERANCE);
    op["spindle_rpm"] = json!(num(spec, "spindle_rpm")?);
    op["work_offset"] = json!(1);
    op["tool_number"] = number.clone();
    op["length_register"] = spec.get("length_register").cloned().unwrap_or(number);
    op["coolant"] = spec["coolant"].clone();
    if plunge {
        op["plunge_mm_min"] = json!(num(spec, "plunge_mm_min")?);
    }
    Ok(())
}

/// (depth_z, depth_reference, allow_breakthrough) for drilling one hole group.
fn drill_depth(op: &model::Holes, drill: &Value, breakthrough: f64, stock_bottom: f64, op_id: &str, notes: &mut Vec<String>) -> Result<(f64, &'static str, f64), String> {
    let (d, bottom_z) = (op.diameter, op.bottom_z);
    let tip = drill_tip_length(drill)?;
    let kind = op.bottom.as_str();
    if kind == "through" {
        let want = breakthrough;
        let (depth, reference, tip_z);
        match op.exit_clear_mm.flatten() {
            None => (depth, reference, tip_z) = (bottom_z - want, "full_diameter", bottom_z - want - tip),
            Some(clear) => {
                let room = clear - EXIT_MARGIN; // how far the tip may go past the exit
                if room >= tip {
                    let through = want.min(room - tip);
                    (depth, reference, tip_z) = (bottom_z - through, "full_diameter", bottom_z - through - tip);
                    if through < want {
                        notes.push(format!("{op_id}: part material {} mm beyond the exit: drilled only {} mm past it at full diameter", show(clear), show(r(through))));
                    }
                } else {
                    let z = bottom_z - room.max(0.);
                    (depth, reference, tip_z) = (z, "tip", z);
                    notes.push(format!("{op_id}: part material {} mm beyond the exit: the ⌀{} drill cannot reach full diameter at the exit without cutting it; finish it another way", show(clear), show(d)));
                }
            }
        }
        let mut allow = 0.;
        if tip_z < stock_bottom - 1e-9 {
            notes.push(format!("{op_id}: the drill tip goes {} mm below the stock bottom: support the part clear of the holes (spoilboard, parallels)", show(r(stock_bottom - tip_z))));
            allow = stock_bottom - tip_z + 0.01;
        }
        return Ok((depth, reference, allow));
    }
    if kind == "drill_point" {
        // quiddity's depth ends where the cone starts: full diameter there.
        notes.push(format!("{op_id}: ⌀{} drill-point holes: full diameter at the model's depth; the point ends {} mm deeper, at the {}° drill's angle (the model's cone angle is not read)", show(d), show(r(tip)), drill["point_angle"]));
        return Ok((bottom_z, "full_diameter", 0.));
    }
    if kind == "flat" {
        notes.push(format!("{op_id}: ⌀{} flat-bottomed holes: the drill's tip stops at the bottom, so full diameter ends {} mm short of it and a point is left", show(d), show(r(tip))));
    } else {
        notes.push(format!("{op_id}: ⌀{} holes with an unknown bottom: the drill's tip stops at the model's depth", show(d)));
    }
    Ok((bottom_z, "tip", 0.))
}

/// The Bore floor for a hole group: through holes go past the exit as far as the stock (camlib
/// bores no lower) and any part material beyond allow.
fn bore_floor(op: &model::Holes, breakthrough: f64, stock_bottom: f64, op_id: &str, notes: &mut Vec<String>) -> f64 {
    let bottom_z = op.bottom_z;
    if op.bottom != "through" {
        return bottom_z;
    }
    let mut past = breakthrough;
    if let Some(clear) = op.exit_clear_mm.flatten() {
        past = past.min((clear - EXIT_MARGIN).max(0.));
    }
    let floor = stock_bottom.max(bottom_z - past);
    if floor > bottom_z - 0.05 {
        notes.push(format!("{op_id}: ⌀{} through holes are bored to the exit and no further (the stock or the part ends there): expect a skin or burr to clean up", show(op.diameter)));
    }
    floor
}

fn bore(op_id: &str, spec: &Value, centers: &[Point2], diameter: f64, floor: f64, clearance: f64, retract: f64) -> Result<Value, String> {
    let mut out = json!({
        "kind": "bore", "id": op_id, "tool": id(spec), "centers_mm": centers, "diameter_mm": diameter,
        "floor_z_mm": floor, "stepdown_mm": num(spec, "stepdown_mm")?,
        "radial_stepover_mm": num(spec, "stepover_mm")?.min(num(spec, "diameter")? / 2.),
        "radial_allowance_mm": 0.0, "bottom_allowance_mm": 0.0, "boundary_tolerance_mm": 0.01, "clockwise": true,
        "entry_feed_mm_min": num(spec, "plunge_mm_min")?, "clearance_z_mm": clearance,
        "retract_feed_mm_min": spec.get("retract_feed_mm_min").and_then(Value::as_f64).unwrap_or(num(spec, "feed_mm_min")?),
        "retract_z_mm": retract, "feed_z_mm": retract,
    });
    cutting(&mut out, spec, false)?;
    Ok(out)
}

/// A slot's outline, counter-clockwise: its two straight sides and its round ends.
fn obround(a: [f64; 2], b: [f64; 2], radius: f64) -> Value {
    let length = (b[0] - a[0]).hypot(b[1] - a[1]);
    let (ux, uy) = ((b[0] - a[0]) / length, (b[1] - a[1]) / length);
    let (nx, ny) = (-uy * radius, ux * radius);
    json!([
        [a[0] - nx, a[1] - ny, 0.0],
        [b[0] - nx, b[1] - ny, 1.0],
        [b[0] + nx, b[1] + ny, 0.0],
        [a[0] + nx, a[1] + ny, 1.0],
    ])
}

fn region(name: &str, outer: &[Vertex], holes: &[Vec<Vertex>]) -> Value {
    let holes: Vec<Value> = holes.iter().map(|h| json!({"vertices": h})).collect();
    json!({
        "version": 1, "units": "mm", "name": name, "boundary_error_mm": 0.0,
        "components": [{"outer": {"vertices": outer}, "holes": holes}],
        "source": {"plan": PLAN_FORMAT},
    })
}

/// camlib's surface mesh: triangles as they are up to 1024, then points shared by exact value.
fn surface(op: &model::Roughing) -> Result<Value, String> {
    let p: &[f64] = op.positions.as_deref().ok_or("roughing has no positions")?;
    let idx: Vec<usize> = op.indices.as_ref().ok_or("roughing has no indices")?.iter().map(|x| *x as usize).collect();
    let mut out = json!({
        "version": 1, "units": "mm", "surface_error_mm": op.surface_error_mm,
        "source": {"plan": PLAN_FORMAT},
    });
    let point = |i: usize| [p[3 * i], p[3 * i + 1], p[3 * i + 2]];
    // A triangle with no area has no surface, and camlib refuses a mesh that has one.
    let has_area = |t: &&[usize; 3]| {
        let (a, b, c) = (point(t[0]), point(t[1]), point(t[2]));
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt() > NO_AREA
    };
    let triangles: Vec<&[usize; 3]> = idx.as_chunks::<3>().0.iter().filter(|t| has_area(t)).collect();
    if triangles.len() < 1024 {
        out["triangles"] = json!(triangles.iter().map(|t| [point(t[0]), point(t[1]), point(t[2])]).collect::<Vec<_>>());
    } else {
        let mut lookup = std::collections::HashMap::new();
        let (mut vertices, mut indices) = (vec![], vec![]);
        for t in triangles {
            let mut row = [0usize; 3];
            for (k, i) in t.iter().enumerate() {
                let q = point(*i);
                row[k] = *lookup.entry(q.map(f64::to_bits)).or_insert_with(|| {
                    vertices.push(q);
                    vertices.len() - 1
                });
            }
            indices.push(row);
        }
        out["vertices"] = json!(vertices);
        out["indices"] = json!(indices);
    }
    Ok(out)
}

#[derive(Clone)]
pub struct Job {
    /// Export the finished stock only when a successor needs it.
    pub return_stock: bool,
    /// Source-frame part bounds after a declared release/cut-free step.
    pub crop_stock_to: Option<[[f64; 3]; 2]>,
    pub setup: String,
    /// camlib's manifest.
    pub manifest: Value,
    /// Real setup stock bottom; the camlib simulation may include tap backing below it.
    pub stock_bottom_mm: f64,
    pub notes: Vec<String>,
    /// Pocket mouths that preceding roughing may have exposed. Camlib must admit each.
    pub local_pocket_tops: HashMap<String, f64>,
}

/// The tool capp chose for an operation, or why there is none (its note, said where it is cut).
type Tool<'a> = Result<&'a Value, Option<String>>;
/// The operation to add to the job and the tool it cuts with, or none to add.
type Built<'a> = Option<(Value, &'a Value)>;

/// The operation's tool and that tool as the operation cuts with it (`cutting_data`), or else its
/// note in the log and no operation.
macro_rules! tool_or_skip {
    ($tool:expr, $technology:expr, $notes:expr) => {
        match $tool {
            Ok(spec) => (spec, cutting_data(spec, $technology)),
            Err(note) => {
                if let Some(note) = note {
                    $notes.push(note);
                }
                return Ok(None);
            }
        }
    };
}

/// The cutting data capp chose for an operation, if any.
type Technology<'t> = Option<&'t Map<String, Value>>;

/// One setup as its operations are cut: what they are cut against, and what they build up.
struct SetupCut<'a> {
    plan: &'a Plan,
    library_data: &'a Value,
    settings: Settings,
    setup: &'a Setup,
    setup_id: &'a str,
    /// The simulation stock's corners: the low one may go below the setup's stock for through taps.
    lo: [f64; 3],
    hi: &'a [f64; 3],
    stock_bottom: f64,
    breakthrough: f64,
    clearance: f64,
    retract: f64,
    tap_travel: HashMap<String, f64>,
    operations: Vec<Value>,
    used: Vec<&'a Value>,
    notes: Vec<String>,
    /// How deep each hole is open at its full diameter, once cut: a thread must not go lower.
    full_diameter_z: HashMap<String, f64>,
    drill_tip_z: HashMap<String, f64>,
    /// The coarsest stock grid the operations can be checked on, if one needs a finer one.
    needs_cell: Option<f64>,
    local_pocket_tops: HashMap<String, f64>,
}

impl<'a> SetupCut<'a> {
    fn new(plan: &'a Plan, library_data: &'a Value, settings: &Settings, tools: &[&'a Value], setup: &'a Setup) -> Result<Self, String> {
        let breakthrough = settings.breakthrough_mm;
        let clearance_above = settings.clearance_mm;
        let retract_above = settings.retract_mm;
        let setup_id = setup.id.as_str();
        let mut stock_lo = setup.stock.min;
        let mut tap_travel: HashMap<String, f64> = HashMap::new();
        for op in &setup.operations {
            let Cut::Thread(thread) = &op.cut else { continue };
            if !thread.through {
                continue;
            }
            // An unresolved tool is `null` here, as it was read from the plan.
            let tool = json!(op.tool.as_ref().and_then(Option::as_ref));
            if let Some(tap) = tools.iter().find(|t| t["id"] == tool && t["type"] == "tap") {
                let extra = tap_through_travel(tap, thread.pitch)?;
                for feature in &thread.features {
                    tap_travel.insert(feature.to_owned(), extra);
                }
                let floor = thread.bottom_z - extra;
                stock_lo[2] = stock_lo[2].min(floor);
            }
        }
        // camlib requires the tapping tip plus clearance within StockSpec. Model the extra
        // through travel as conservative solid backing, drilled away before the tap enters.
        // This lower bound belongs only to simulation: every machining limit and material
        // comparison still uses the setup's real stock bottom.
        let hi = &setup.stock.max;
        let top = hi[2];
        let stock_bottom = setup.stock.min[2];
        let breakthrough = if setup.flip_role.as_deref() == Some("sacrificial_grip") {
            breakthrough.min(capp::rules::workholding()["flip_breakthrough_mm"].as_f64().unwrap())
        } else { breakthrough };
        let clearance = top + clearance_above;
        let retract = (top + retract_above).min(clearance);
        Ok(SetupCut {
            plan, library_data, settings: settings.clone(), setup, setup_id, lo: stock_lo, hi, stock_bottom, breakthrough, clearance, retract, tap_travel,
            operations: vec![], used: vec![], notes: vec![], full_diameter_z: HashMap::new(), drill_tip_z: HashMap::new(),
            needs_cell: None, local_pocket_tops: HashMap::new(),
        })
    }

    fn use_tool(&mut self, spec: &'a Value) {
        if !self.used.iter().any(|u| id(u) == id(spec)) {
            self.used.push(spec);
        }
    }
}

/// One camlib job for each setup of a plan whose operations name their tools (`capp::resolve`).
pub fn jobs(plan: &Value, library_data: &Value) -> Result<(Vec<Job>, Vec<String>), String> {
    if plan["format"] != PLAN_FORMAT {
        return Err("not a step2cam plan".into());
    }
    let plan = Plan::deserialize(plan).map_err(|e| format!("the plan does not decode: {e}"))?;
    jobs_from(&plan, library_data)
}

/// [`jobs`] for a plan as types (its format is not checked).
pub(crate) fn jobs_from(plan: &Plan, library_data: &Value) -> Result<(Vec<Job>, Vec<String>), String> {
    let tools: Vec<&Value> = library_data.get("tools").and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default();
    let settings = Settings::new(library_data)?;
    let (mut jobs, mut log) = (vec![], vec![]);
    for setup in &plan.setups {
        // Copies cut from one blank: the roughing takes every copy's surface (#194).
        let laid = laid_out(setup);
        let setup = laid.as_ref().unwrap_or(setup);
        let mut cx = SetupCut::new(plan, library_data, &settings, &tools, setup)?;
        cut_operations(&mut cx, &tools)?;
        if cx.operations.is_empty() {
            log.extend(cx.notes);
            log.push(format!("setup {}: nothing to cut", cx.setup_id));
            continue;
        }
        jobs.push(job(cx)?);
    }
    Ok((jobs, log))
}

/// A setup with copies of the part (`Setup::copies`, #194), with its roughing's surface made of
/// every copy's, so roughing, flats and the material check take all of them. `None` without
/// copies.
fn laid_out(setup: &Setup) -> Option<Setup> {
    let offsets = copy_offsets(setup);
    if offsets.len() < 2 { return None }
    let mut laid = setup.clone();
    // Roughing, and the part's surface kept when roughing is not cut, take the whole blank: every
    // copy's surface, so the material check sees them all.
    let surface = laid.part_surface.as_deref_mut().into_iter();
    for op in laid.operations.iter_mut().chain(surface) {
        let Cut::Roughing(rough) = &mut op.cut else { continue };
        let (Some(p), Some(idx)) = (rough.positions.as_ref(), rough.indices.as_ref()) else { continue };
        let count = (p.len() / 3) as u64;
        let (mut positions, mut indices) = (Vec::with_capacity(p.len() * offsets.len()), Vec::with_capacity(idx.len() * offsets.len()));
        for (k, d) in offsets.iter().enumerate() {
            positions.extend(p.chunks(3).flat_map(|v| [v[0] + d[0], v[1] + d[1], v[2]]));
            indices.extend(idx.iter().map(|i| i + count * k as u64));
        }
        (rough.positions, rough.indices) = (Some(positions), Some(indices));
    }
    Some(laid)
}

/// Each copy's offset in the setup's X and Y: its offset in the model, turned into the setup.
fn copy_offsets(setup: &Setup) -> Vec<[f64; 2]> {
    let (Some(copies), Some(rotation)) = (setup.copies.as_ref(), setup.rotation) else { return vec![[0., 0.]] };
    copies.iter().map(|v| {
        let row = |i: usize| (0..3).map(|j| f64::from(rotation[i][j]) * v[j]).sum::<f64>();
        [row(0), row(1)]
    }).collect()
}

/// A cut moved by `d` in the setup's X and Y, for a copy of the part.
fn shifted(cut: &Cut, d: [f64; 2]) -> Cut {
    let p = |q: &mut [f64; 2]| { q[0] += d[0]; q[1] += d[1]; };
    let v = |q: &mut [f64; 3]| { q[0] += d[0]; q[1] += d[1]; };
    let mut out = cut.clone();
    match &mut out {
        Cut::Facing { .. } | Cut::Roughing(_) | Cut::Flats { .. } => {}
        Cut::SpotDrill(c) => c.spots.iter_mut().for_each(|s| p(&mut s.center)),
        Cut::Holes(c) => c.centers.iter_mut().for_each(p),
        Cut::Ream(c) => c.centers.iter_mut().for_each(p),
        Cut::Counterbore(c) => c.centers.iter_mut().for_each(p),
        Cut::Thread(c) => c.centers.iter_mut().for_each(p),
        Cut::Slot(c) => { p(&mut c.a); p(&mut c.b); }
        Cut::VChannel(c) => { p(&mut c.a); p(&mut c.b); }
        Cut::Notch(c) => c.outer.iter_mut().for_each(v),
        Cut::WallFinish(c) => c.outer.iter_mut().for_each(v),
        Cut::EdgeChamfer(c) => { c.outer.iter_mut().for_each(v); c.holes.iter_mut().flatten().for_each(v); }
    }
    out
}

/// Each operation of the setup, in order, as camlib cuts it, or a note saying why it is not cut.
/// With copies, each operation but facing, roughing and flats (which take the whole blank) is
/// cut on every copy before the next: `top-3-holes`, `top-3-holes.copy2`, ….
fn cut_operations<'a>(cx: &mut SetupCut<'a>, tools: &[&'a Value]) -> Result<(), String> {
    let setup = cx.setup;
    let offsets = copy_offsets(setup);
    for (n, op) in setup.operations.iter().enumerate() {
        let whole = matches!(op.cut, Cut::Facing { .. } | Cut::Roughing(_) | Cut::Flats { .. });
        for (k, d) in offsets.iter().enumerate() {
            if k > 0 && whole { break }
            let moved = (k > 0).then(|| shifted(&op.cut, *d));
            let (before, notes) = (cx.operations.len(), cx.notes.len());
            cut_operation(cx, tools, n, op, moved.as_ref().unwrap_or(&op.cut))?;
            if k > 0 {
                // The copy's operations, and what is kept for them, are named as its; what it says
                // that copy 1 has already said is said once.
                let base = format!("{}-{}-{}", cx.setup_id, n + 1, op.cut.kind().name());
                let ours = |id: &str| id == base || id.starts_with(&format!("{base}-"));
                let copy = |id: &str| format!("{id}.copy{}", k + 1);
                for out in &mut cx.operations[before..] {
                    let id = out["id"].as_str().unwrap_or_default().to_owned();
                    if ours(&id) {
                        out["id"] = json!(copy(&id));
                        if let Some(z) = cx.local_pocket_tops.get(&id).copied() { cx.local_pocket_tops.insert(copy(&id), z); }
                    }
                }
                let earlier: Vec<String> = cx.notes[..notes].to_vec();
                let mut i = notes;
                while i < cx.notes.len() {
                    if earlier.contains(&cx.notes[i]) { cx.notes.remove(i); continue }
                    if let Some((id, rest)) = cx.notes[i].split_once(':').filter(|(id, _)| ours(id)) {
                        cx.notes[i] = format!("{}:{rest}", copy(id));
                    }
                    i += 1;
                }
            }
        }
    }
    Ok(())
}

/// One operation, as camlib cuts it, cutting `cut` (the operation's own, or a copy's).
fn cut_operation<'a>(cx: &mut SetupCut<'a>, tools: &[&'a Value], n: usize, op: &'a Operation, cut: &Cut) -> Result<(), String> {
    {
        let op_id = format!("{}-{}-{}", cx.setup_id, n + 1, op.cut.kind().name());
        // Every kind capp plans, `capp::resolve` gives a tool or a note.
        let Some(tool) = &op.tool else {
            return Err(format!("{op_id} names no tool: resolve the plan's tools with capp::finish first"));
        };
        // The tool capp chose, or why there is none (said at the point the operation is cut).
        let tool = match tool {
            Some(name) => Ok(*tools.iter().find(|t| id(t) == name).ok_or_else(|| format!("{op_id}: no tool {name:?} in the library"))?),
            None => Err(op.tool_note.as_ref().and_then(Option::as_ref).map(|n| format!("{op_id}: {n}"))),
        };
        let technology = op.technology.as_ref();
        let built = match cut {
            Cut::Facing { floor_z } => facing(cx, *floor_z, technology, &op_id, tool)?,
            Cut::Roughing(rough) => roughing(cx, rough, technology, &op_id, tool)?,
            Cut::Flats { floor_z, .. } => flats(cx, *floor_z, technology, &op_id, tool)?,
            Cut::SpotDrill(spot) => spot_drill(cx, spot, technology, &op_id, tool)?,
            Cut::Holes(holes_op) => holes(cx, holes_op, technology, &op_id, tool)?,
            Cut::Counterbore(bore_op) => counterbore(cx, bore_op, technology, &op_id, tool)?,
            Cut::Thread(thread_op) => thread(cx, thread_op, technology, &op_id, tool)?,
            Cut::Ream(ream_op) => ream(cx, ream_op, technology, &op_id, tool)?,
            Cut::Slot(slot_op) => slot(cx, slot_op, technology, &op_id, tool)?,
            Cut::Notch(notch_op) => notch(cx, notch_op, technology, &op_id, tool)?,
            Cut::VChannel(channel) => v_channel(cx, channel, technology, &op_id, tool)?,
            Cut::WallFinish(wall) => wall_finish(cx, wall, technology, &op_id, tool)?,
            Cut::EdgeChamfer(chamfer) => edge_chamfer(cx, chamfer, technology, &op_id, tool)?,
        };
        if let Some((operation, spec)) = built {
            cx.operations.push(operation);
            cx.use_tool(spec);
        }
    }
    Ok(())
}

fn facing<'a>(cx: &mut SetupCut<'a>, floor_z: f64, technology: Technology, op_id: &str, tool: Tool<'a>) -> Result<Built<'a>, String> {
    let (spec, s_cut) = tool_or_skip!(tool, technology, cx.notes);
    let s = &s_cut;
    let stepover = num(s, "stepover_mm")?.min(num(s, "diameter")? / 2.);
    let mut out = json!({
        "kind": "facing", "id": op_id, "tool": id(s), "floor_z_mm": floor_z,
        "stepdown_mm": num(s, "stepdown_mm")?, "stepover_mm": stepover, "clearance_z_mm": cx.clearance,
        "axis": "x", "mode": "zigzag", "reverse": false, "entry_air_gap_mm": 1.0, "edge_overlap_mm": null,
    });
    if let Some(margin) = cx.setup.flip_seating.as_ref().and_then(|seat| seat["residual_margin_mm"].as_f64()) {
        out["edge_overlap_mm"] = json!(margin);
    }
    cutting(&mut out, s, true)?;
    Ok(Some((out, spec)))
}

fn roughing<'a>(cx: &mut SetupCut<'a>, op: &model::Roughing, technology: Technology, op_id: &str, tool: Tool<'a>) -> Result<Built<'a>, String> {
    let (spec, s_cut) = tool_or_skip!(tool, technology, cx.notes);
    let s = &s_cut;
    let setup = cx.setup;
    let stepover = num(s, "stepover_mm")?.min(num(s, "diameter")? / 2.);
    let error = op.surface_error_mm;
    let radial = cx.settings.radial_allowance_mm.max(2. * error);
    let bottom = cx.settings.bottom_allowance_mm.max(2. * error);
    let mut out = json!({
        "kind": "roughing", "omit_empty_cuts": true, "id": op_id, "tool": id(s), "target": surface(op)?,
        "clearing": {"kind": "raster", "stepover_mm": stepover, "routing": "economical"},
        "top_z_mm": op.top_z, "floor_z_mm": op.floor_z,
        "stepdown_mm": num(s, "stepdown_mm")?, "clearance_z_mm": cx.clearance,
        "radial_allowance_mm": radial, "bottom_allowance_mm": bottom, "clockwise": true,
        "entry": {"kind": "stock_edge_or_helix", "angle_rad": ENTRY_ANGLE_DEG.to_radians()},
        "limits": {"contain": stock_band(cx, op_id, num(s, "diameter")? / 2.)},
    });
    cutting(&mut out, s, true)?;
    cx.notes.push(format!("{op_id}: clears in raster passes ({}), leaving {} mm on the walls and {} mm on the floors ({}); enters from the stock edge or by a {ENTRY_ANGLE_DEG}° helix ({}); its tool centre stays within one cutter radius and {} mm of the stock ({})",
        cite("process.roughing.clearing"), show(radial), show(bottom), cite("process.roughing.allowance"), cite("process.entry.helix"), show(REGION_AIR_MM), cite("process.roughing.region")));
    if setup.flip_role.as_deref() == Some("sacrificial_grip") && op.web_mm == 0. {
        cx.notes.push(format!("{op_id}: clears {} mm from the walls to the part bottom; sacrificial bottom stock retains the grip and is faced off in bottom setup", show(radial)));
        if crate::setup_stock::sawn_apart(setup) {
            let copies = setup.copies.as_ref().map_or(1, Vec::len);
            cx.notes.push(format!("{op_id}: the {copies} copies stay joined by the sacrificial stock below the part bottom: saw them apart, then finish each in turn in the next setup"));
        }
    } else {
        let separation = crate::setup_stock::breakout(setup, cx.plan.part.as_ref());
        let left = match separation.as_ref() {
            Some(step) if step["kind"] == "cut_free" => format!("leaves a {} mm band of uncut walls below Z{}", show(op.web_mm), show(op.floor_z)),
            Some(_) => format!("leaves a {} mm web below the part bottom",show(op.web_mm)),
            None => format!("leaves stock below Z{}",show(op.floor_z)),
        };
        cx.notes.push(format!("{op_id}: clears {} mm from the walls and {left}; side cutting respects the setup clamping cap when vise jaw dimensions are supplied; stock below the cap is left for a later setup", show(radial)));
        // Copies from one blank (#194) stay joined by what is left below them.
        let copies = setup.copies.as_ref().map_or(1, Vec::len);
        if copies > 1 {
            let free = match separation.as_ref() {
                Some(step) if step["kind"] == "cut_free" => "support them and cut each free (for example, saw them apart), then finish the band by hand or in a later setup",
                Some(_) => "support them and break each out of the web, then clean its witness",
                None => "cut them apart off the machine",
            };
            cx.notes.push(format!("{op_id}: the {copies} copies stay joined by the stock below Z{}: {free}", show(op.floor_z)));
        }
    }
    Ok(Some((out, spec)))
}

/// Where a roughing cutter may be: the setup's stock grown by its diameter and `REGION_AIR_MM`, so
/// its centre comes at most one radius and that air off the stock. camlib's own roughing
/// region is the stock grown by four times the tool's reach, which it rasters through in air.
fn stock_band(cx: &SetupCut<'_>, op_id: &str, radius: f64) -> Value {
    let grow = 2. * radius + REGION_AIR_MM;
    let ([x0, y0, _], [x1, y1, _]) = (cx.lo, *cx.hi);
    let (x0, y0, x1, y1) = (x0 - grow, y0 - grow, x1 + grow, y1 + grow);
    region(&format!("{op_id}-stock"), &[[x0, y0, 0.], [x1, y0, 0.], [x1, y1, 0.], [x0, y1, 0.]], &[])
}

fn flats<'a>(cx: &mut SetupCut<'a>, floor_z: f64, technology: Technology, op_id: &str, tool: Tool<'a>) -> Result<Built<'a>, String> {
    let setup = cx.setup;
    let rough = setup.operations.iter().find_map(|o| match &o.cut { Cut::Roughing(rough) => Some(rough), _ => None });
    let (spec, s_cut) = tool_or_skip!(tool, technology, cx.notes);
    let rough = rough.ok_or("flats with no roughing to follow")?;
    let s = &s_cut;
    let stepover = num(s, "stepover_mm")?.min(num(s, "diameter")? / 2.);
    let mut out = json!({
        "kind": "flat", "id": op_id, "tool": id(s), "surface": surface(rough)?,
        "floor_z_mm": floor_z, "stepover_mm": stepover, "clearance_z_mm": cx.clearance,
        "retract_z_mm": cx.retract, "feed_z_mm": cx.retract,
        // The roughing before it leaves its floor allowance standing, and camlib does not plunge a flat end
        // mill into stock: it ramps down along the run, at the roughing's entry angle.
        // A run shorter than one leg of that ramp is ramped back and forth over spans of at least a cutter diameter.
        "entry": {"kind": "ramp", "angle_rad": ENTRY_ANGLE_DEG.to_radians(), "min_length_mm": num(s, "diameter")?},
    });
    cutting(&mut out, s, true)?;
    out["tolerance_mm"] = json!(FLATS_TOLERANCE);
    Ok(Some((out, spec)))
}

/// Adds one drilling operation per spot depth itself, so it has none to return.
fn spot_drill<'a>(cx: &mut SetupCut<'a>, op: &model::SpotDrill, technology: Technology, op_id: &str, tool: Tool<'a>) -> Result<Built<'a>, String> {
    let (spec, cut) = tool_or_skip!(tool, technology, cx.notes);
    // A plan group can contain different mouth heights and spot diameters.
    // camlib has one absolute tip Z per drilling operation.
    let mut depths: Vec<(f64, Vec<Point2>)> = vec![];
    for spot in &op.spots {
        let z = spot.top_z - spot.depth.ok_or("missing number depth")?;
        if let Some((_, centers)) = depths.iter_mut().find(|(depth, _)| *depth == z) {
            centers.push(spot.center);
        } else {
            depths.push((z, vec![spot.center]));
        }
    }
    for (i, (z, centers)) in depths.into_iter().enumerate() {
        let mut out = json!({
            "kind":"drilling", "id":format!("{op_id}-{}", i + 1), "tool":id(spec),
            "centers_mm":centers, "depth_z_mm":z, "depth_reference":"tip",
            "peck_mm":null, "peck_mode":"full_retract", "dwell_s":0.2,
            "retract_z_mm":cx.retract, "chip_break_lift_mm":1.0, "reentry_clearance_mm":0.5,
            "allow_breakthrough_mm":0., "clearance_z_mm":cx.clearance,
            "retract_feed_mm_min":num(&cut, "feed_mm_min")?,
        });
        cutting(&mut out, &cut, false)?;
        cx.operations.push(out);
    }
    cx.use_tool(spec);
    Ok(None)
}

fn holes<'a>(cx: &mut SetupCut<'a>, op: &model::Holes, technology: Technology, op_id: &str, tool: Tool<'a>) -> Result<Built<'a>, String> {
    let d = op.diameter;
    let breakthrough = op.features.iter().filter_map(|f| cx.tap_travel.get(f)).copied().fold(cx.breakthrough, f64::max);
    let (chosen, chosen_cut) = tool_or_skip!(tool, technology, cx.notes);
    if chosen["type"] == "drill" {
        let drill = &chosen_cut;
        let (depth, reference, allow) = drill_depth(op, drill, breakthrough, cx.stock_bottom, op_id, &mut cx.notes)?;
        let open_z = if reference == "full_diameter" { depth } else { depth + drill_tip_length(drill)? };
        cx.full_diameter_z.extend(op.features.iter().map(|f| (f.clone(), open_z)));
        let tip_z = if reference == "full_diameter" { depth - drill_tip_length(drill)? } else { depth };
        cx.drill_tip_z.extend(op.features.iter().map(|f| (f.clone(), tip_z)));
        let peck = |key: &str| technology.and_then(|t| t.get(key)).cloned().unwrap_or(Value::Null);
        let mut out = json!({
            "kind": "drilling", "id": op_id, "tool": id(drill), "centers_mm": op.centers, "depth_z_mm": depth,
            "depth_reference": reference, "peck_mm": peck("peck_mm"), "peck_mode": peck("peck_mode"),
            "retract_z_mm": cx.retract, "chip_break_lift_mm": 1.0, "reentry_clearance_mm": 0.5,
            "allow_breakthrough_mm": allow, "clearance_z_mm": cx.clearance,
            "retract_feed_mm_min": drill.get("retract_feed_mm_min").and_then(Value::as_f64).unwrap_or(num(drill, "feed_mm_min")?),
        });
        cutting(&mut out, drill, false)?;
        Ok(Some((out, chosen)))
    } else {
        let mill = &chosen_cut;
        let floor = bore_floor(op, breakthrough, through_bottom(cx), op_id, &mut cx.notes);
        cx.full_diameter_z.extend(op.features.iter().map(|f| (f.clone(), floor)));
        Ok(Some((bore(op_id, mill, &op.centers, d, floor, cx.clearance, cx.retract)?, chosen)))
    }
}

fn counterbore<'a>(cx: &mut SetupCut<'a>, op: &model::Counterbore, technology: Technology, op_id: &str, tool: Tool<'a>) -> Result<Built<'a>, String> {
    let d = op.diameter;
    let (spec, mill_cut) = tool_or_skip!(tool, technology, cx.notes);
    let mill = &mill_cut;
    Ok(Some((bore(op_id, mill, &op.centers, d, op.floor_z, cx.clearance, cx.retract)?, spec)))
}

/// Ream drilled pilot holes to size: down to where the pilot is open at full diameter (past the
/// exit of a through hole, as its drilling allowed), feeding in and out as a G85 cycle.
fn ream<'a>(cx: &mut SetupCut<'a>, op: &model::Ream, technology: Technology, op_id: &str, tool: Tool<'a>) -> Result<Built<'a>, String> {
    let label = format!("⌀{} {} ({})", show(op.diameter), op.fit, op.features.join(", "));
    if op.features.iter().any(|f| !cx.full_diameter_z.contains_key(f)) {
        cx.notes.push(format!("{op_id}: {label}: the pilot hole is not cut, so it is not reamed"));
        return Ok(None);
    }
    let (spec, cut) = tool_or_skip!(tool, technology, cx.notes);
    let open_z = op.features.iter().map(|f| cx.full_diameter_z[f]).fold(f64::MIN, f64::max);
    if open_z > op.bottom_z + 1e-6 {
        cx.notes.push(format!("{op_id}: {label}: the pilot is open at full diameter only to Z{open_z:.3}, above the bore's end at Z{:.3}; not reamed", op.bottom_z));
        return Ok(None);
    }
    // camlib reams no lower than the stock: a through hole at the stock's bottom is reamed to it.
    let depth = open_z.max(cx.stock_bottom);
    if op.bottom == "through" && depth > op.bottom_z - 0.05 {
        cx.notes.push(format!("{op_id}: {label}: the reamer stops at the exit (the stock or the part ends there), so its lead does not clear it: check the exit end of the bore"));
    }
    let mut out = json!({
        "kind": "reaming", "id": op_id, "tool": id(spec), "centers_mm": op.centers,
        "pilot_diameter_mm": num(spec, "pilot_diameter")?, "depth_z_mm": depth,
        "clearance_z_mm": cx.clearance, "retract_z_mm": cx.retract,
        "retract_feed_mm_min": cut.get("retract_feed_mm_min").and_then(Value::as_f64).unwrap_or(num(&cut, "feed_mm_min")?),
    });
    cutting(&mut out, &cut, false)?;
    cx.notes.push(format!("{op_id}: {label}: reamed with {} from the ⌀{} pilot, feeding in and out (G85); check the fit with a gauge", id(spec), show(num(spec, "pilot_diameter")?)));
    Ok(Some((out, spec)))
}

/// A thread whose hole is cut and open deep enough: what tapping and thread milling both use.
struct Thread<'b> {
    op: &'b model::Thread,
    op_id: &'b str,
    /// The thread's spec and features, as the notes name it.
    label: String,
    features: Vec<String>,
    open_z: f64,
    bottom_z: f64,
    major: f64,
    start: f64,
    pitch: f64,
}

fn thread<'a>(cx: &mut SetupCut<'a>, op: &model::Thread, technology: Technology, op_id: &str, tool: Tool<'a>) -> Result<Built<'a>, String> {
    let thread = format!("{} ({})", op.spec, op.features.join(", "));
    let features = op.features.clone();
    if features.iter().any(|f| !cx.full_diameter_z.contains_key(f)) {
        cx.notes.push(format!("{op_id}: {thread}: the hole is not cut, so it is not threaded"));
        return Ok(None);
    }
    let open_z = features.iter().map(|f| cx.full_diameter_z[f]).fold(f64::MIN, f64::max);
    let bottom_z = op.bottom_z;
    if bottom_z < open_z - 1e-6 {
        cx.notes.push(format!("{op_id}: {thread}: the thread would end {} mm below where the hole reaches full diameter; not threaded", show(r(open_z - bottom_z))));
        return Ok(None);
    }
    let (mill, mill_cut) = tool_or_skip!(tool, technology, cx.notes);
    let (major, start, pitch) = (op.major, op.start_diameter, op.pitch);
    let thread = Thread { op, op_id, label: thread, features, open_z, bottom_z, major, start, pitch };
    if mill["type"] == "tap" {
        tap(cx, thread, mill, mill_cut)
    } else {
        thread_mill(cx, thread, mill, mill_cut)
    }
}

fn tap<'a>(cx: &mut SetupCut<'a>, thread: Thread<'_>, mill: &'a Value, tap: Value) -> Result<Built<'a>, String> {
    let Thread { op, op_id, label: thread, features, open_z, bottom_z, pitch, .. } = thread;
    let tip = bottom_z - num(mill, "chamfer_pitches")? * pitch;
    if tip - pitch < open_z - 1e-6 {
        cx.notes.push(format!("{op_id}: {thread}: tap tip Z{tip:.3} plus {pitch:.3} mm bottom clearance needs full diameter to Z{:.3}; actual drilled floor Z{open_z:.3}; not tapped", tip - pitch));
        return Ok(None);
    }
    let out = json!({
        "kind": "tapping", "id": op_id, "tool": id(mill), "centers_mm": op.centers,
        "pitch_mm": pitch, "hand": mill.get("hand").and_then(Value::as_str).unwrap_or("right"),
        "depth_z_mm": tip, "bottom_clearance_mm": pitch,
        "clearance_z_mm": cx.clearance, "retract_z_mm": cx.retract, "feed_z_mm": cx.retract,
        "tolerance_mm": DRILLING_TOLERANCE, "spindle_rpm": num(&tap, "spindle_rpm")?,
        "work_offset": 1, "tool_number": mill["number"],
        "length_register": mill.get("length_register").unwrap_or(&mill["number"]), "coolant": tap["coolant"],
    });
    // Tapping derives synchronized feed from pitch × rpm; no feed field.
    cx.notes.push(format!("{op_id}: {thread}: tapped {} (pitch {}, {} hand), full thread {} mm, tip Z{} with {}; check with a gauge", op.spec, show(pitch), mill.get("hand").and_then(Value::as_str).unwrap_or("right"), show(op.top_z - bottom_z), show(tip), id(mill)));
    if op.through {
        let (setup, plan) = (cx.setup, cx.plan);
        // Transform the part's model-space box into this setup's Z axis.
        let (rotation, part, origin) = (setup.rotation.ok_or("bad stock")?, plan.part.as_ref().ok_or("bad stock")?, setup.origin_model.ok_or("bad stock")?);
        let part_bottom = (0..3).fold(0., |z, i| {
            let direction = f64::from(rotation[2][i]);
            let edge = if direction < 0. { part.max } else { part.min };
            z + direction * (edge[i] - origin[i])
        });
        let below = |z: f64| format!("{:.2}", ((part_bottom - z).max(0.) * 100. - 1e-6).ceil() / 100.).trim_end_matches('0').trim_end_matches('.').to_string();
        let drill_tip = features.iter().filter_map(|f| cx.drill_tip_z.get(f)).copied().reduce(f64::min);
        if let Some(drill_tip) = drill_tip {
            cx.notes.push(format!("{op_id}: the tap tip goes {} mm and its drill tip {} mm below the part's bottom (drill full diameter {} mm below): keep the hole clear of parallels", below(tip), below(drill_tip), below(open_z)));
        }
    }
    Ok(Some((out, mill)))
}

fn thread_mill<'a>(cx: &mut SetupCut<'a>, thread: Thread<'_>, mill: &'a Value, mill_cut: Value) -> Result<Built<'a>, String> {
    let Thread { op, op_id, label: thread, bottom_z, major, start, pitch, .. } = thread;
    let spec = mill;
    // The neck's clearance from the drilled wall, on the thread's final path circle.
    let neck_room = start / 2. - (major / 2. - num(mill, "diameter")? / 2.) - num(mill, "neck_diameter")? / 2.;
    // Descent proves a disk enlarged by twice the operation tolerance.
    // Every touched cell must also fit inside the drilled bore.
    let entry_room = (start - num(mill, "diameter")?) / 2. - 2. * DRILLING_TOLERANCE;
    let room = neck_room.min(entry_room);
    if room <= 0. {
        cx.notes.push(format!("{op_id}: {thread}: {} has no positive cutter entry clearance at the operation tolerance", id(mill)));
        return Ok(None);
    }
    let (lo, hi) = (&cx.lo, cx.hi);
    let cell = room / (2f64.sqrt() * THREAD_CELL_SAFETY);
    let cells = (hi[0] - lo[0]) / cell * (hi[1] - lo[1]) / cell;
    if cells > MAX_STOCK_CELLS {
        cx.notes.push(format!("{op_id}: {thread}: {}'s neck passes {} mm from the hole wall; proving that needs a {} mm stock grid, too fine for this part (use a thread mill with a narrower neck)", id(mill), show(r(neck_room)), show(r(cell))));
        return Ok(None);
    }
    cx.needs_cell = Some(cx.needs_cell.map_or(cell, |c: f64| c.min(cell)));
    let mill = &mill_cut;
    // camlib retains CCW internal climb milling and reverses Z feed
    // for a left-hand helix (top-down instead of bottom-up).
    let right_hand = op.hand.as_deref() != Some("left");
    let hand = if right_hand { "right" } else { "left" };
    let mut out = json!({
        "kind": "thread_mill", "id": op_id, "tool": id(mill), "centers_mm": op.centers, "internal": true,
        "diameter_mm": major, "start_diameter_mm": start, "pitch_mm": pitch, "right_hand": right_hand, "climb": true,
        "top_z_mm": op.top_z, "bottom_z_mm": bottom_z,
        "radial_passes": mill.get("radial_passes").and_then(Value::as_u64).unwrap_or(RADIAL_PASSES),
        "spring_passes": mill.get("spring_passes").and_then(Value::as_u64).unwrap_or(SPRING_PASSES),
        "clearance_z_mm": cx.clearance, "retract_z_mm": cx.retract, "feed_z_mm": cx.retract,
    });
    cutting(&mut out, mill, true)?;
    cx.notes.push(format!("{op_id}: {thread}: thread milled to the ⌀{} major diameter (pitch {}, {hand} hand) with {}; check the fit with a gauge or screw before taking the part off", show(major), show(pitch), id(mill)));
    Ok(Some((out, spec)))
}

// Purchased thickness below the requested blank is sacrificial, not extra breakthrough.
fn through_bottom(cx: &SetupCut<'_>) -> f64 {
    cx.setup.stock_size.as_ref().and_then(|size| size["requested_mm"][2].as_f64())
        .map_or(cx.stock_bottom, |height| cx.hi[2]-height)
}

fn slot<'a>(cx: &mut SetupCut<'a>, op: &model::Slot, technology: Technology, op_id: &str, tool: Tool<'a>) -> Result<Built<'a>, String> {
    let width = op.width;
    let (spec, mill_cut) = tool_or_skip!(tool, technology, cx.notes);
    let mill = &mill_cut;
    let mut floor = op.floor_z;
    if op.bottom == "through" {
        let exit = floor;
        floor = through_bottom(cx).max(exit - cx.breakthrough);
        if floor > exit - 0.05 {
            if cx.stock_bottom < exit - 1e-6 {
                let flip_faces_backing = cx.setup.flip_role.as_deref() == Some("sacrificial_grip")
                    && cx.plan.setups.iter().any(|s| s.flip_seating.is_some() && s.operations.iter()
                        .any(|o| matches!(o.cut, Cut::Facing { .. }) && matches!(o.tool, Some(Some(_)))));
                let removal = if flip_faces_backing {
                    "faced off in the flip setup"
                } else { "left for a later setup or cut-off" };
                cx.notes.push(format!("{op_id}: the {} mm slot is cut to the exit; material left under the slot is sacrificial backing, {removal}", show(width)));
            } else {
                cx.notes.push(format!("{op_id}: the {} mm slot is cut to the exit and no further (the stock ends there): expect a skin or burr to clean up", show(width)));
            }
        }
    }
    let mut out = json!({
        "kind": "pocket", "id": op_id, "tool": id(mill),
        "region": {
            "version": 1, "units": "mm", "name": op_id, "boundary_error_mm": 0.0,
            "components": [{"outer": {"vertices": obround(op.a, op.b, width / 2.)}, "holes": []}],
            "source": {"plan": PLAN_FORMAT},
        },
        "top_z_mm": op.top_z, "floor_z_mm": floor,
        "stepdown_mm": num(mill, "stepdown_mm")?, "stepover_mm": num(mill, "stepover_mm")?.min(num(mill, "diameter")? / 2.),
        "clearance_z_mm": cx.clearance, "radial_allowance_mm": 0.0, "bottom_allowance_mm": 0.0,
        "entry": {"kind": "helix", "angle_rad": ENTRY_ANGLE_DEG.to_radians()},
        "retract_z_mm": cx.retract, "feed_z_mm": cx.retract,
    });
    cutting(&mut out, mill, true)?;
    Ok(Some((out, spec)))
}

fn notch<'a>(cx: &mut SetupCut<'a>, op: &model::Notch, technology: Technology, op_id: &str, tool: Tool<'a>) -> Result<Built<'a>, String> {
    let (spec, mill_cut) = tool_or_skip!(tool, technology, cx.notes);
    let mill = &mill_cut;
    let mut floor = op.floor_z;
    if op.bottom == "through" {
        floor = through_bottom(cx).max(floor - cx.breakthrough);
    }
    // A prior roughing pass may have exposed the local pocket mouth.
    // Camlib scans the remaining stock and proves assembly clearance before
    // admitting this lower top; this declaration is not a clearance verdict.
    let local_top = Some(op.wall_top).filter(|z| cx.operations.iter().any(|o|
        o["kind"] == "roughing" && o["floor_z_mm"].as_f64().is_some_and(|floor| floor <= *z)));
    if let Some(z) = local_top { cx.local_pocket_tops.insert(op_id.to_owned(), z); }
    let mut out = json!({
        "kind": "pocket", "id": op_id, "tool": id(mill), "region": region(op_id, &op.outer, &[]),
        "top_z_mm": op.top_z, "floor_z_mm": floor,
        "stepdown_mm": num(mill, "stepdown_mm")?, "stepover_mm": num(mill, "stepover_mm")?.min(num(mill, "diameter")? / 2.),
        "clearance_z_mm": cx.clearance, "radial_allowance_mm": 0.0, "bottom_allowance_mm": 0.0,
        "entry": {"kind": "helix", "angle_rad": ENTRY_ANGLE_DEG.to_radians()},
        "retract_z_mm": cx.retract, "feed_z_mm": cx.retract,
    });
    cutting(&mut out, mill, true)?;
    Ok(Some((out, spec)))
}

fn v_channel<'a>(cx: &mut SetupCut<'a>, op: &model::VChannel, technology: Technology, op_id: &str, tool: Tool<'a>) -> Result<Built<'a>, String> {
    let (spec, bit_cut) = tool_or_skip!(tool, technology, cx.notes);
    let bit = &bit_cut;
    let (half, depth) = ((num(bit, "angle")? / 2.).to_radians().tan(), op.depth);
    let left = op.width / 2. - half * depth;
    if left > 0.005 {
        cx.notes.push(format!("{op_id}: {} is a {}° bit in a {}° channel: its walls keep up to {} mm at the top", id(bit), show(num(bit, "angle")?), show(op.angle), show(r(left))));
    }
    let a = op.a;
    let mut out = json!({
        "kind": "trace", "id": op_id, "tool": id(bit),
        "paths": [{"start_mm": a, "segments": [{"kind": "line", "end_mm": op.b}]}],
        "top_z_mm": op.top_z, "depth_z_mm": op.root_z, "stepdown_mm": num(bit, "stepdown_mm")?,
        "clearance_z_mm": cx.clearance, "retract_z_mm": cx.retract, "feed_z_mm": cx.retract,
    });
    cutting(&mut out, bit, true)?;
    Ok(Some((out, spec)))
}

fn wall_finish<'a>(cx: &mut SetupCut<'a>, op: &model::WallFinish, technology: Technology, op_id: &str, tool: Tool<'a>) -> Result<Built<'a>, String> {
    let (spec, mill_cut) = tool_or_skip!(tool, technology, cx.notes);
    let mill = &mill_cut;
    // A straight tangent lead one cutter radius long (camlib's contour offers no arc lead), where
    // the outline is convex: camlib starts the loop where it chooses, and only on a convex outline
    // is every tangent of the tool path clear of the part. The lead extends the loop's first
    // stroke backwards, so where the loop starts on a straight wall, or where an arc meets one,
    // it runs along that wall and the cutter still comes down against it.
    let lead = if convex(&op.outer) { num(mill, "diameter")? / 2. } else { 0. };
    let mut out = json!({
        "kind": "contour", "id": op_id, "tool": id(mill), "region": region(op_id, &op.outer, &[]),
        "boundaries": "outer", "floor_z_mm": op.floor_z, "stepdown_mm": num(mill, "stepdown_mm")?,
        "clearance_z_mm": cx.clearance, "radial_allowance_mm": 0.0, "bottom_allowance_mm": 0.0,
        "boundary_tolerance_mm": 0.01, "reverse": true, "lead_in_mm": lead, "lead_out_mm": lead,
        "retract_z_mm": cx.retract, "feed_z_mm": cx.retract,
    });
    cutting(&mut out, mill, true)?;
    cx.notes.push(if lead > 0. {
        format!("{op_id}: comes down {} mm back along the tangent of its loop start and leads onto the loop, and off it the same way; camlib chooses the start, and where that is on a straight wall or where an arc meets one, the cutter still comes down against that wall ({})", show(lead), cite("process.wall_finish.lead"))
    } else {
        format!("{op_id}: plunges at the wall with no lead, as its outline is not convex and a tangent lead could cut into the part ({})", cite("process.wall_finish.lead"))
    });
    Ok(Some((out, spec)))
}

/// Whether an outline (vertices with bulges, as camlib takes them) is convex: every turn, arcs
/// included, goes the same way. Arcs are walked in eight steps.
fn convex(outer: &[Vertex]) -> bool {
    let mut points = vec![];
    for (i, a) in outer.iter().enumerate() {
        let b = outer[(i + 1) % outer.len()];
        points.push([a[0], a[1]]);
        if a[2] != 0. {
            // The arc's centre and sweep from the chord and bulge = tan(sweep / 4).
            let sweep = 4. * a[2].atan();
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let chord = dx.hypot(dy);
            let radius = chord / (2. * (sweep / 2.).sin());
            let off = radius * (sweep / 2.).cos();
            let centre = [(a[0] + b[0]) / 2. - dy / chord * off, (a[1] + b[1]) / 2. + dx / chord * off];
            let start = (a[1] - centre[1]).atan2(a[0] - centre[0]);
            for k in 1..8 {
                let t = start + sweep * k as f64 / 8.;
                points.push([centre[0] + radius.abs() * t.cos(), centre[1] + radius.abs() * t.sin()]);
            }
        }
    }
    let n = points.len();
    let turns: Vec<f64> = (0..n).map(|i| {
        let (a, b, c) = (points[i], points[(i + 1) % n], points[(i + 2) % n]);
        (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0])
    }).collect();
    turns.iter().all(|t| *t >= -1e-9) || turns.iter().all(|t| *t <= 1e-9)
}

fn edge_chamfer<'a>(cx: &mut SetupCut<'a>, op: &model::EdgeChamfer, technology: Technology, op_id: &str, tool: Tool<'a>) -> Result<Built<'a>, String> {
    let width = op.width;
    let (spec, mill_cut) = tool_or_skip!(tool, technology, cx.notes);
    let mill = &mill_cut;
    let mut out = json!({
        "kind": "chamfer", "id": op_id, "tool": id(mill), "region": region(op_id, &op.outer, &op.holes),
        "boundaries": op.boundaries, "top_z_mm": op.top_z, "width_mm": width,
        "clearance_z_mm": cx.clearance, "tip_clearance_mm": TIP_CLEARANCE, "width_step_mm": width.min(1.0),
        "boundary_tolerance_mm": 0.01, "reverse": false, "lead_in_mm": 0.0, "lead_out_mm": 0.0,
        "retract_z_mm": cx.retract, "feed_z_mm": cx.retract,
    });
    cutting(&mut out, mill, true)?;
    if let Some(radius) = op.radius { cx.notes.push(format!("{op_id}: the model's r{} top edges are cut as {} mm 45° chamfers meeting the round at its middle, not as the round; the bottom edges are not cut", show(radius), show(width))); }
    Ok(Some((out, spec)))
}

/// camlib's manifest for a setup whose operations are cut.
fn job(mut cx: SetupCut<'_>) -> Result<Job, String> {
    let setup_id = cx.setup_id;
    let [x0, y0, _] = cx.lo;
    let [x1, y1, _] = *cx.hi;
    let cell = stock_cell(&mut cx, (x1 - x0).max(y1 - y0));
    let (gauge_z, change_xy, first_gauge) = tool_change(&mut cx, [x0, y0])?;
    let material = material(&mut cx)?;
    let scene = scene(cx.setup.clamping.as_ref(), setup_id);
    let helix: Vec<&str> = cx.operations.iter().filter(|o| o["entry"]["kind"] == "helix").filter_map(|o| o["id"].as_str()).collect();
    if !helix.is_empty() {
        cx.notes.push(format!("setup {setup_id}: {} enter by a {ENTRY_ANGLE_DEG}° helix ({})", helix.join(", "), cite("process.entry.helix")));
    }
    // What the library leaves unsaid of the tools the setup uses, and camlib is told instead.
    let unsaid = |key: &str| cx.used.iter().filter(|t| t.get(key).is_none()).map(|t| id(t)).collect::<Vec<_>>().join(", ");
    let (no_flutes, no_material) = (unsaid("flutes"), unsaid("material"));
    if !no_flutes.is_empty() {
        cx.notes.push(format!("setup {setup_id}: the library gives no flute count for {no_flutes}: camlib is told {DEFAULT_DRILL_FLUTES} for a drill or spot drill, {DEFAULT_FLUTES} for any other tool ({})", cite("tool.flutes.default")));
    }
    if !no_material.is_empty() {
        cx.notes.push(format!("setup {setup_id}: the library gives no material for {no_material}: camlib is told {DEFAULT_TOOL_MATERIAL} ({})", cite("tool.material.default")));
    }
    let manifest = json!({
        "version": 1,
        "run": {"id": format!("step2cam-{setup_id}"), "revision": "1"},
        "stock": {"version": 1, "units": "mm", "min_mm": cx.lo, "max_mm": cx.hi, "cell_size_mm": cell, "max_cells": u32::MAX},
        "tools": cx.used.iter().map(|t| assembly(t)).collect::<Result<Vec<_>, _>>()?,
        "initial_position_mm": [change_xy[0], change_xy[1], gauge_z - first_gauge],
        "sweep": {"tolerance_mm": 1e-5, "chord_error_mm": 0.002, "max_tip_step_mm": 0.1, "max_segments": 100000,
                  "max_scratch_cells": u32::MAX, "max_changed_cells": u32::MAX, "max_cell_visits": 100000000},
        "operations": cx.operations,
        "verification": {"scene": scene, "material": material, "stock_contact": {
            "tolerance_mm": 1e-5, "spatial_resolution_mm": 0.001, "max_nodes": 200000, "max_cell_reads": 2000000, "max_findings": 128}},
        "tool_change": {"gauge_z_mm": gauge_z, "xy_mm": change_xy},
        "rapid_retracts": true,
    });
    Ok(Job { return_stock: false, crop_stock_to: None, setup: setup_id.to_string(), manifest, stock_bottom_mm: cx.stock_bottom, notes: cx.notes, local_pocket_tops: cx.local_pocket_tops })
}

/// The stock grid's cell: the library's, or one from the stock's larger side, made finer if a
/// thread mill needs it.
fn stock_cell(cx: &mut SetupCut<'_>, span: f64) -> f64 {
    let setup_id = cx.setup_id;
    let cell = match cx.library_data.get("cell_size_mm").and_then(Value::as_f64).filter(|c| *c != 0.) {
        Some(c) => c,
        None => format!("{:.2}", span / 400.).parse::<f64>().unwrap_or(0.1).max(0.1),
    };
    match cx.needs_cell {
        Some(needed) if needed < cell => {
            // Rounded down to a whole micrometre, so the grid is never coarser than needed.
            let fine = (needed * 1000.).floor() / 1000.;
            cx.notes.push(format!("setup {setup_id}: stock grid {} mm, fine enough to prove the thread mill's entry and neck clear of the hole wall", show(fine)));
            fine
        }
        _ => cell,
    }
}

/// Where the machine changes tools, (gauge_z, xy, the first tool's gauge length), with each
/// operation's clearance plane put at the tip of a tool waiting there when it is that plane.
fn tool_change(cx: &mut SetupCut<'_>, origin: [f64; 2]) -> Result<(f64, [f64; 2], f64), String> {
    let (setup_id, library_data, setup) = (cx.setup_id, cx.library_data, cx.setup);
    let [x0, y0] = origin;
    // Where the machine leaves each new tool: the spindle's gauge line at `gauge_z` over X Y.
    let gauges = cx.used.iter().map(|t| Ok(num(t, "stickout")? + num(t, "holder_length")?)).collect::<Result<Vec<f64>, String>>()?;
    let lowest = cx.clearance + gauges.iter().copied().fold(f64::MIN, f64::max);
    let gauge_z = match library_data.get("tool_change_gauge_z_mm").and_then(Value::as_f64) {
        None => lowest,
        Some(z) if z < lowest => {
            return Err(format!("tool_change_gauge_z_mm {} puts a tool tip below the clearance height in setup {setup_id}: it must be at least {}", show(z), show(r(lowest))));
        }
        Some(z) => z,
    };
    let change_xy = match library_data.get("tool_change_xy_mm").and_then(Value::as_array) {
        Some(xy) if xy.len() == 2 => [xy[0].as_f64().unwrap_or(x0), xy[1].as_f64().unwrap_or(y0)],
        _ => [x0, y0],
    };
    let used = &cx.used;
    let first = cx.operations[0]["tool"].as_str().unwrap_or("");
    let first_gauge = used.iter().zip(&gauges).find(|(t, _)| id(t) == first).map_or(0., |(_, g)| *g);
    for op in &mut cx.operations {
        let gauge = used.iter().zip(&gauges).find(|(t, _)| t["id"] == op["tool"]).map(|(_, g)| *g).ok_or("operation tool has no gauge length")?;
        let tip = gauge_z - gauge;
        let clearance = num(op, "clearance_z_mm")?;
        // Canonicalize the same intended plane after gauge subtraction.
        // Fractional carried tops can otherwise introduce a sub-nanometre
        // lift that camlib correctly refuses as a zero-length line.
        let roundoff = 8. * f64::EPSILON * gauge_z.abs().max(gauge.abs()).max(clearance.abs()).max(1.);
        if (setup.flip_seating.as_ref().is_some_and(Value::is_object) && op["kind"] == "facing") || (tip-clearance).abs() <= roundoff {
            op["clearance_z_mm"] = json!(tip);
        }
    }
    Ok((gauge_z, change_xy, first_gauge))
}

/// camlib's comparison of the finished stock with the part, where the part is known.
fn material(cx: &mut SetupCut<'_>) -> Result<Value, String> {
    let (setup_id, setup, operations) = (cx.setup_id, cx.setup, &cx.operations);
    // The whole part is known only where roughing is planned, whether or not camlib accepted it.
    // A thread cuts past the bore the mesh shows, so the stock is compared just before threads.
    let part = setup.operations.iter().find(|o| matches!(o.cut, Cut::Roughing(_))).or(setup.part_surface.as_deref());
    // Tapping uses the pre-drill diameter and retains thread flanks; unlike thread
    // milling it does not cut beyond the modelled bore, so comparison stays enabled.
    let first_thread = operations.iter().position(|o| o["kind"] == "thread_mill");
    let Some(rough) = part.filter(|_| first_thread != Some(0)) else {
        return Ok(json!([]));
    };
    let Cut::Roughing(rough) = &rough.cut else {
        return Err("roughing has no positions".into());
    };
    let z = rough.positions.as_ref().ok_or("roughing has no positions")?.iter().skip(2).step_by(3).copied();
    // The stock can go below the part: everything above the base is what is compared.
    let base = z.fold(cx.stock_bottom, f64::min);
    let after = first_thread.map(|i| operations[i - 1]["id"].clone());
    if first_thread.is_some() {
        cx.notes.push(format!("setup {setup_id}: the finished stock is compared with the part before thread milling, which is not checked this way"));
    }
    let mut options = json!({"max_tile_nodes": COMPARISON_NODES, "max_boundary_tests": COMPARISON_BUDGET, "max_findings": COMPARISON_FINDINGS});
    if let Some(tolerance) = cx.settings.gouge_tolerance_mm {
        options["gouge_tolerance_mm"] = json!(tolerance);
    }
    Ok(json!([{"after_operation": after, "options": options, "target": {
        "version": 1, "units": "mm", "id": format!("step2cam-{setup_id}-part"), "revision": "1",
        "surface": surface(rough)?, "base_z_mm": base,
        // surface_error_mm bounds the mesh's distance from the part both ways, so the
        // part lies between the mesh solid eroded and dilated by it. Without saying so
        // camlib proves no material under the mesh, and cannot find a definite gouge.
        "source_enclosure": "offset",
    }}]))
}

/// The workholding camlib checks the tool against, if the setup has clamping.
fn scene(clamping: Option<&Value>, setup_id: &str) -> Value {
    let Some(clamping) = clamping else {
        return Value::Null;
    };
    let bodies = ["jaws", "parallels"].into_iter().flat_map(|key| clamping[key].as_array().into_iter().flatten()).map(|body| {
        let (lo, hi) = (&body["min"], &body["max"]);
        json!({"id": body["id"], "role": "fixture", "z_min_mm": lo[2], "z_max_mm": hi[2], "z_error_mm": 0.,
            "footprint": {"version": 1, "units": "mm", "name": body["id"], "boundary_error_mm": 0.,
                "components": [{"outer": {"vertices": [[lo[0], lo[1], 0.], [hi[0], lo[1], 0.], [hi[0], hi[1], 0.], [lo[0], hi[1], 0.]]}, "holes": []}]}})
    }).collect::<Vec<_>>();
    json!({"scene": {"version": 1, "units": "mm", "id": format!("{setup_id}-workholding"), "revision": "1",
        "work_to_machine": camlib::motion::WorkFrame::identity(), "bodies": bodies, "machine": null}})
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stepped plate laid out three times along X (#194), finished with the example tools.
    fn laid_stepped_plate() -> (Plan, Value) {
        let read = |p: &str| -> Value { serde_json::from_str(&std::fs::read_to_string(format!("{}/../{p}", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap() };
        let mut library = read("examples/tools.example.json");
        library["decisions"] = json!([{"rule": "setup.layout", "subject": "part", "choice": {"copies": [1, 3], "gap_mm": 8}, "source": "user", "reason": "a batch"}]);
        let (a, m) = (read("tests/fixtures/synthetic/stepped-plate.analysis.json"), read("tests/fixtures/synthetic/stepped-plate.mesh.json"));
        let mut plan = capp::flip::plan(&a, &m, &library).unwrap();
        capp::finish(&mut plan, &library, &[]).unwrap();
        (serde_json::from_value(plan).unwrap(), library)
    }

    #[test]
    fn every_copy_of_a_notch_keeps_its_lower_top() {
        let (plan, library) = laid_stepped_plate();
        assert!(plan.setups[0].copies.is_some());
        let (jobs, _) = jobs_from(&plan, &library).unwrap();
        let tops = &jobs[0].local_pocket_tops;
        let notches: Vec<&String> = tops.keys().filter(|k| !k.contains(".copy")).collect();
        assert!(!notches.is_empty(), "{tops:?}");
        for id in notches {
            for k in [2, 3] { assert_eq!(tops.get(&format!("{id}.copy{k}")), tops.get(id), "{tops:?}"); }
        }
    }

    #[test]
    fn the_part_surface_kept_without_roughing_holds_every_copy() {
        let (mut plan, _) = laid_stepped_plate();
        let setup = &mut plan.setups[0];
        let n = setup.operations.iter().position(|o| matches!(o.cut, Cut::Roughing(_))).unwrap();
        setup.part_surface = Some(Box::new(setup.operations.remove(n)));
        let count = |s: &Setup| match &s.part_surface.as_ref().unwrap().cut { Cut::Roughing(r) => (r.positions.as_ref().unwrap().len(), r.indices.as_ref().unwrap().len()), _ => unreachable!() };
        let (p, i) = count(setup);
        let laid = laid_out(setup).unwrap();
        assert_eq!(count(&laid), (3 * p, 3 * i));
    }

    #[test]
    fn only_an_outline_turning_one_way_is_convex() {
        // A rounded rectangle, anticlockwise, with its corners as 90° arcs (bulge tan 22.5°).
        let b = (std::f64::consts::PI / 8.).tan();
        let rounded = [[2., 5., b], [5., 2., 0.], [99., 2., b], [102., 5., 0.], [102., 55., b], [99., 58., 0.], [5., 58., b], [2., 55., 0.]];
        assert!(convex(&rounded));
        // Clockwise: each vertex in reverse order takes the edge that ended at it, its bulge negated.
        let n = rounded.len();
        let clockwise: Vec<Vertex> = (0..n).rev().map(|k| [rounded[k][0], rounded[k][1], -rounded[(k + n - 1) % n][2]]).collect();
        assert!(convex(&clockwise));
        // The same rectangle with a notch in one side, or with a corner rounded inwards, is not.
        let notched = [[2., 5., b], [5., 2., 0.], [48., 2., 0.], [48., 6., 0.], [56., 6., 0.], [56., 2., 0.], [99., 2., b], [102., 5., 0.], [102., 55., b], [99., 58., 0.], [5., 58., b], [2., 55., 0.]];
        assert!(!convex(&notched));
        let mut hollow = rounded;
        hollow[0][2] = -b;
        assert!(!convex(&hollow));
        assert!(convex(&[[60., 43.86, 0.], [44., 43.86, 0.], [36., 30., 0.], [44., 16.14, 0.], [60., 16.14, 0.], [68., 30., 0.]]));
    }

    #[test]
    fn chamfer_cone_height_accepts_nominal_equality_without_extending_short_flutes() {
        let mut spec = json!({
            "id": "cm12", "type": "chamfer_mill", "diameter": 12.,
            "tip_diameter": 2.5, "angle": 90., "flute_length": 4.75,
            "overall_length": 70., "stickout": 15.,
            "holder_length": 76.2, "holder_diameter": 50.,
        });
        let cutter = |spec: &Value| -> camlib::tool::Cutter {
            serde_json::from_value(assembly(spec).unwrap()["cutter"].clone()).unwrap()
        };
        let equal = cutter(&spec);
        assert!(equal.prepare().is_ok(), "nominal cone-height flutes must be accepted");
        assert_eq!(spec["flute_length"], 4.75, "catalogue input must remain unchanged");

        spec["flute_length"] = json!(4.74);
        let short = cutter(&spec);
        assert_eq!(short.cutting_length_mm, 4.74);
        assert_eq!(short.prepare().err().unwrap(), "cutting length does not contain the complete tool tip geometry");

        spec["flute_length"] = json!(6.);
        let longer = cutter(&spec);
        assert_eq!(longer.cutting_length_mm, 6.);
        assert!(longer.prepare().is_ok());
    }
}
