//! A layout of copies (#194), judged on the finished plan: the part is planned singly and on
//! one blank that holds every copy, both are finished on trial with the shop's resources, and
//! the layout is used only when the part is then cut in one setup, its blank is cut on the
//! machine and fits the vise, and no cut reaches past the gap into the next copy.

use crate::model::{Cut, Plan, Setup};
use crate::plan::{Layout, Options, Single, laid_out, planned_singly};
use crate::plan::{display_position, r};
use serde_json::Value;

/// The plan for `options`, with its layout judged on the finished plans.
pub(crate) fn build(analysis: &Value, mesh: &Value, options: &Options, resources: &Value) -> Result<Plan, String> {
    let Some(layout) = options.layout else { return crate::plan::build(analysis, Some(mesh), options) };
    let single = crate::plan::build(analysis, Some(mesh), &Options { layout: None, ..options.clone() })?;
    let alone = Single::of(&finished(&single, resources).unwrap_or_else(|_| single.clone()), &options.rough_from);
    if !alone.others.is_empty() {
        return Ok(planned_singly(single, &layout, &alone.needs_others()));
    }
    let laid = laid_out(analysis, Some(mesh), options, &layout, &alone)?;
    match refusal(&laid, &single, options, &layout, resources) {
        None => Ok(laid),
        Some(why) => Ok(planned_singly(single, &layout, &why)),
    }
}

/// `plan` finished on trial.
fn finished(plan: &Plan, resources: &Value) -> Result<Plan, String> {
    let mut trial = plan.clone();
    crate::settle::finish_plan(&mut trial, resources, &[])?;
    Ok(trial)
}

/// Why the laid-out plan is not used, if it is not.
fn refusal(laid: &Plan, single: &Plan, options: &Options, layout: &Layout, resources: &Value) -> Option<String> {
    let blank = laid.setups.iter().find(|s| s.copies.is_some())?;
    let size = |s: &Setup| [0, 1, 2].map(|i| s.stock.max[i] - s.stock.min[i]);
    let blank_mm = size(blank);
    let said = crate::plan::sides(blank_mm);
    // A blank wider than the vise opens, both ways round, where the part alone is not.
    if let Some(opening) = options.stock_width_limit {
        let narrow = |m: [f64; 3]| m[0].min(m[1]);
        let alone = single.setups.iter().find(|s| s.id == blank.id).map(|s| narrow(size(s)));
        if narrow(blank_mm) > opening + 1e-9 && alone.is_none_or(|w| w <= opening + 1e-9) {
            return Some(format!("its {said} mm blank is wider than the vise opens ({} mm) whichever way it is held", display_position(opening)));
        }
    }
    let trial = match finished(laid, resources) {
        Ok(trial) => trial,
        Err(e) => return Some(format!("its plan does not finish: {e}")),
    };
    let setup = trial.setups.iter().find(|s| s.copies.is_some())?;
    if setup.operations.is_empty() {
        let prefix = format!("setup {} is not cut: ", setup.id);
        let why = trial.warnings.iter().find_map(|w| w.strip_prefix(&prefix)).unwrap_or("nothing of it is cut");
        return Some(format!("its {said} mm blank is not cut: {why}"));
    }
    let others = Single::of(&trial, &options.rough_from);
    if !others.others.is_empty() {
        return Some(others.needs_others());
    }
    too_close(&trial, setup, layout, resources).map(|(op, reach, axis)| format!(
        "{op} reaches {} mm past the part along {axis}, beyond the {} mm gap into the next copy: a gap of at least {} mm is needed",
        display_position(r(reach)), display_position(layout.gap_mm), display_position((reach * 10.).ceil() / 10.)))
}

/// The operation that reaches furthest past the part toward a neighbouring copy, by how far and
/// along which axis, when that is further than the gap. Each cut's reach is its geometry and its
/// tool: a wall finish runs a tool radius outside the outline and leads on along a tangent for
/// another; a chamfer mill's body is a radius outside its edge; a notch's region already runs
/// past the part; a slot's ends are its width; a V-bit and a hole tool are a radius round their
/// path or centre.
fn too_close(plan: &Plan, setup: &Setup, layout: &Layout, resources: &Value) -> Option<(String, f64, &'static str)> {
    let normalized = crate::resources::normalize(resources).ok()?;
    let library = normalized.as_ref();
    let diameter = |tool: &str| library["tools"].as_array()?.iter().find(|t| t["id"] == tool)?["diameter"].as_f64();
    let part = plan.part.as_ref()?;
    let (rotation, origin) = (setup.rotation?, setup.origin_model?);
    // The part's box in the setup's X and Y.
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for corner in 0..8 {
        let p: [f64; 3] = std::array::from_fn(|i| if corner >> i & 1 == 1 { part.max[i] } else { part.min[i] });
        for (axis, row) in rotation.iter().take(2).enumerate() {
            let v = (0..3).map(|j| f64::from(row[j]) * (p[j] - origin[j])).sum::<f64>();
            lo[axis] = lo[axis].min(v);
            hi[axis] = hi[axis].max(v);
        }
    }
    let mut worst: Option<(String, f64, &'static str)> = None;
    for (n, op) in setup.operations.iter().enumerate() {
        let Some(Some(tool)) = &op.tool else { continue };
        let d = diameter(tool).unwrap_or(0.);
        let mut points: Vec<[f64; 2]> = vec![];
        let grow = match &op.cut {
            Cut::Facing { .. } | Cut::Roughing(_) | Cut::Flats { .. } => continue,
            Cut::WallFinish(c) => { points.extend(c.outer.iter().map(|v| [v[0], v[1]])); d }
            Cut::EdgeChamfer(c) => { points.extend(c.outer.iter().map(|v| [v[0], v[1]])); d / 2. }
            Cut::Notch(c) => { points.extend(c.outer.iter().map(|v| [v[0], v[1]])); 0. }
            Cut::Slot(c) => { points.extend([c.a, c.b]); c.width / 2. }
            Cut::VChannel(c) => { points.extend([c.a, c.b]); d / 2. }
            Cut::SpotDrill(c) => { points.extend(c.spots.iter().map(|s| s.center)); d / 2. }
            Cut::Holes(c) => { points.extend(c.centers.iter().copied()); d / 2. }
            Cut::Ream(c) => { points.extend(c.centers.iter().copied()); d / 2. }
            Cut::Counterbore(c) => { points.extend(c.centers.iter().copied()); d / 2. }
            Cut::Thread(c) => { points.extend(c.centers.iter().copied()); d / 2. }
        };
        for (axis, name, used) in [(0, "X", layout.columns > 1), (1, "Y", layout.rows > 1)] {
            if !used { continue }
            let reach = points.iter().map(|p| (lo[axis] - (p[axis] - grow)).max(p[axis] + grow - hi[axis])).fold(0., f64::max);
            if reach > layout.gap_mm + 1e-6 && worst.as_ref().is_none_or(|w| reach > w.1) {
                worst = Some((format!("{}-{}-{} ({tool})", setup.id, n + 1, op.cut.kind().name()), reach, name));
            }
        }
    }
    worst
}
