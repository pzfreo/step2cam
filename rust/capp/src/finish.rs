//! Surface finishes the drawing asks for, against the finishes the shop states its tools leave
//! (`finish_ra_um`, #183). A through hole whose faces need a finer finish than any drill of its
//! size is stated to leave is reamed, when a reamer of its size is stated to leave it.

use crate::model::{Cut, Holes, Operation, Plan, Ream};
use crate::resources::Library;
use crate::plan::display_position;
use crate::trace::Trace;
use serde_json::{Value, json};

const RULE: &str = "process.ream_for_finish";

/// The preferred Ra values of ISO 1302 (N1 to N12), in µm. With no unit written, a number is read
/// as µm only when it is one of them: an inch drawing's `63` or `Ra 125` (µin) is not read.
const SERIES: [f64; 12] = [0.025, 0.05, 0.1, 0.2, 0.4, 0.8, 1.6, 3.2, 6.3, 12.5, 25., 50.];

/// The roughness a finish asks for, in µm Ra: `Ra 1.6`, `Ra1.6 µm`, `1.6`, `Ra 0,8`. None for a
/// finish stated otherwise (`Rz 6.3`, `N7`, µin, a note in words), and for a number with no unit
/// off the ISO 1302 series.
pub(crate) fn ra(finish: &str) -> Option<f64> {
    let text = finish.trim().trim_start_matches('√').trim();
    let lower = text.to_lowercase();
    if lower.contains("rz") || lower.contains("rmax") || lower.starts_with('n') { return None }
    let rest = lower.strip_prefix("ra").unwrap_or(&lower).trim_start_matches([' ', '=', ':']);
    let number: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',').collect();
    let after = rest[number.len()..].trim();
    let unit = ["µm", "um", "μm", "micron", "microns"].contains(&after);
    if !(unit || after.is_empty() || after == "ra") { return None }
    number.replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.)
        .filter(|v| unit || SERIES.iter().any(|s| (s - v).abs() <= 1e-9))
}

/// The Ra the shop states the tool leaves, in µm.
pub(crate) fn stated(library: &Value, tool: &str) -> Option<f64> {
    library["tools"].as_array()?.iter().find(|t| t["id"] == tool)?["finish_ra_um"].as_f64()
}

/// `Ra 1.6`, as a stated finish is written back.
pub(crate) fn words(ra: f64) -> String {
    format!("Ra {}", display_position(ra))
}

/// The live check (`requirement.finish`) that holds a face-finish note, if one does: a held note
/// is superseded by it, and is judged again each time the plan is finished.
pub(crate) fn held_by(trace: &Trace, note: &Value) -> Option<usize> {
    let id = note["superseded_by"].as_str()?;
    trace.decisions.iter().position(|x| x["id"] == id
        && x["rule"].as_str().is_some_and(|r| r.starts_with("requirement.finish@"))
        && x.get("superseded_by").is_none_or(Value::is_null))
}

/// Whether a decision is a face-finish note still in force: a warning, or one a live check holds.
pub(crate) fn in_force(trace: &Trace, d: &Value) -> bool {
    d.get("face_finish").is_some() && d["outcome"] == "warning" && (d.get("superseded_by").is_none_or(Value::is_null) || held_by(trace, d).is_some())
}

/// The holes each face-specific finish asks for, and its Ra: the finest asked of each hole. A
/// hole counts when the note covers all its faces, or one of its bore faces.
fn asked(trace: &Trace) -> Vec<(String, f64)> {
    let mut out: Vec<(String, f64)> = vec![];
    for d in trace.decisions.iter().filter(|d| in_force(trace, d)) {
        let detail = &d["face_finish"];
        let Some(required) = detail["finish"].as_str().and_then(ra) else { continue };
        let whole = detail["holes"].as_array().into_iter().flatten().filter_map(|h| h["id"].as_str());
        let bores = detail["hole_faces"].as_array().into_iter().flatten().filter(|h| h["bore"] == true).filter_map(|h| h["hole"].as_str());
        for hole in whole.chain(bores) {
            match out.iter_mut().find(|(h, _)| h == hole) {
                Some((_, r)) => *r = r.min(required),
                None => out.push((hole.to_string(), required)),
            }
        }
    }
    out
}

/// Reams the through holes a finish asks more of than the tool that cuts them is stated to leave,
/// where a reamer of their size is stated to leave it: one ream for the holes drilled together
/// that ask it (they are drilled apart from the rest), after their drilling and counterbores, its
/// fit the reamer's own, so that the holes are drilled to its pilot. The reamer is the one the
/// library chooses for that fit, size and depth, so the reamer named is the one that runs. A
/// hole already reamed or threaded is left as it is. Run once tools are chosen, before pilots.
pub(crate) fn ream_for_finish(plan: &mut Plan, library: &Value, trace: &mut Trace) -> Result<(), String> {
    let asked = asked(trace);
    if asked.is_empty() { return Ok(()) }
    let tools = Library::new(library)?;
    let all: Vec<&Value> = library["tools"].as_array().into_iter().flatten().collect();
    let sized = |t: &Value, kind: &str, d: f64| t["type"] == kind && t["diameter"].as_f64().is_some_and(|x| (x - d).abs() <= 1e-6);
    let fine = |t: &Value, required: f64| t["finish_ra_um"].as_f64().is_some_and(|f| f <= required + 1e-9);
    for setup in &mut plan.setups {
        let top = setup.stock.max[2];
        let mut i = 0;
        while i < setup.operations.len() {
            let Cut::Holes(holes) = setup.operations[i].cut.clone() else { i += 1; continue };
            let wanted: Vec<usize> = (0..holes.features.len()).filter(|&k| asked.iter().any(|(h, _)| *h == holes.features[k])).collect();
            let required = wanted.iter().filter_map(|&k| asked.iter().find(|(h, _)| *h == holes.features[k]).map(|(_, r)| *r)).fold(f64::INFINITY, f64::min);
            let overlaps = |o: &Operation, fs: &[String]| o.cut.features().is_some_and(|x| x.iter().any(|f| fs.contains(f)));
            let done = setup.operations.iter().any(|o| matches!(o.cut, Cut::Ream(_) | Cut::Thread(_)) && overlaps(o, &holes.features));
            // The tool that would cut them, as resolving will choose it (a drill of their size, or
            // an end mill boring them); one that already leaves the finish needs nothing more.
            let depth = tools.drill_depth(&holes, top);
            let cutter = setup.operations[i].tool.clone().flatten().and_then(|t| all.iter().copied().find(|x| x["id"] == t.as_str()))
                .or_else(|| tools.drill(holes.diameter, depth).or_else(|| tools.deferred_drill(holes.diameter, depth)).or_else(|| tools.bore_mill(holes.diameter)));
            let cut_fine = cutter.is_some_and(|x| fine(x, required));
            if !required.is_finite() || holes.bottom != "through" || done || cut_fine {
                i += 1;
                continue;
            }
            let d = holes.diameter;
            let pick = |k: &[usize]| -> Holes {
                let mut h = holes.clone();
                h.features = k.iter().map(|&j| holes.features[j].clone()).collect();
                h.centers = k.iter().map(|&j| holes.centers[j]).collect();
                h.countersinks = holes.countersinks.as_ref().map(|c| k.iter().map(|&j| c.get(j).cloned().flatten()).collect());
                h
            };
            let ours = pick(&wanted);
            let ream_of = |fit: &str| Ream { diameter: d, fit: fit.to_string(), top_z: ours.bore_top_z, bottom_z: ours.bottom_z,
                bottom: ours.bottom.clone(), centers: ours.centers.clone(), features: ours.features.clone(), exit_clear_mm: ours.exit_clear_mm };
            // Each fit a reamer of this size is stated fine enough for, and the reamer the library
            // would run for it; the finest of those.
            let mut fits: Vec<&str> = all.iter().filter(|t| sized(t, "reamer", d) && fine(t, required)).filter_map(|t| t["fit"].as_str()).collect();
            fits.dedup();
            let mut chosen: Option<(&Value, String)> = None;
            for fit in fits {
                let Some(r) = tools.reamer(&ream_of(fit), top, None)?.0.filter(|r| fine(r, required)) else { continue };
                if chosen.as_ref().is_none_or(|(c, _)| r["finish_ra_um"].as_f64() < c["finish_ra_um"].as_f64()) { chosen = Some((r, fit.to_string())) }
            }
            let Some((reamer, fit)) = chosen else { i += 1; continue };
            // The holes asking it are drilled apart from the rest.
            if wanted.len() < holes.features.len() {
                let rest: Vec<usize> = (0..holes.features.len()).filter(|k| !wanted.contains(k)).collect();
                setup.operations[i].cut = Cut::Holes(pick(&rest));
                let mut theirs = setup.operations[i].clone();
                theirs.cut = Cut::Holes(ours.clone());
                setup.operations.insert(i + 1, theirs);
                i += 1;
            }
            let n = ours.features.len();
            let named = if n == 1 { format!("the ⌀{} hole", display_position(d)) } else { format!("the {n} ⌀{} holes", display_position(d)) };
            let leaves = words(reamer["finish_ra_um"].as_f64().unwrap());
            let them = if n == 1 { "it" } else { "them" };
            let by = match cutter {
                Some(x) => {
                    let t = x["id"].as_str().unwrap_or_default();
                    match x["finish_ra_um"].as_f64() {
                        Some(f) => format!("{t}, which would cut {them}, is stated to leave {}", words(f)),
                        None => format!("the library states no finish for {t}, which would cut {them}"),
                    }
                }
                None => format!("no drill or end mill here cuts {them} to size"),
            };
            let says = format!("{named} in the {} setup {} reamed with {}, stated to leave {leaves}, for the {} {} faces need: {by}; {} drilled to its pilot first",
                setup.id, if n == 1 { "is" } else { "are" }, reamer["id"].as_str().unwrap_or_default(), words(required),
                if n == 1 { "its" } else { "their" }, if n == 1 { "it is" } else { "they are" });
            let made = trace.decide(RULE, &format!("{}:ream", setup.id), "planned", &says, json!({"features": ours.features, "reamer": reamer["id"], "finish": {"needed_ra_um": required, "stated_ra_um": reamer["finish_ra_um"]}}));
            let mut because: Vec<String> = setup.operations[i].because.clone().unwrap_or_default().into_iter().take(2).collect();
            because.push(made);
            // After the holes' drilling and any counterbore on them (the setup is put in order after).
            let after = (i..setup.operations.len()).filter(|&j| matches!(setup.operations[j].cut, Cut::Holes(_) | Cut::Counterbore(_)) && overlaps(&setup.operations[j], &ours.features)).max().unwrap_or(i);
            setup.operations.insert(after + 1, Operation { cut: Cut::Ream(ream_of(&fit)), tool: None, tool_note: None, because: Some(because), iso14649: None, technology: None });
            i += 1;
        }
    }
    Ok(())
}

/// Whether a ream is one planned for a finish (`process.ream_for_finish`), not for a fit.
pub(crate) fn for_finish(op: &Operation, trace: &Trace) -> bool {
    let cited = format!("{RULE}@");
    op.because.iter().flatten().any(|b| trace.decisions.iter().any(|d| d["id"] == b.as_str() && d["rule"].as_str().is_some_and(|r| r.starts_with(&cited))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finish_is_read_as_ra_in_micrometres() {
        for (text, ra_um) in [("Ra 1.6", Some(1.6)), ("Ra1.6 µm", Some(1.6)), ("1.6", Some(1.6)), ("Ra 0,8", Some(0.8)), ("√Ra 3.2", Some(3.2)), ("Ra = 0.4 um", Some(0.4))] {
            assert_eq!(ra(text), ra_um, "{text}");
        }
        assert_eq!(ra("Ra 1.5 µm"), Some(1.5));
        for text in ["Rz 6.3", "N7", "ground", "Ra 1.6 max lapped", "", "63", "Ra 125", "Ra 32 µin", "Ra 1.5"] {
            assert_eq!(ra(text), None, "{text}");
        }
    }
}
