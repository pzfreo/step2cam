//! Surface finishes the drawing asks for, against the finishes the shop states its tools leave
//! (`finish_ra_um`, #183). A through hole whose faces need a finer finish than any drill of its
//! size is stated to leave is reamed, when a reamer of its size is stated to leave it.

use crate::model::{Cut, Operation, Plan, Ream};
use crate::plan::display_position;
use crate::trace::Trace;
use serde_json::{Value, json};

const RULE: &str = "process.ream_for_finish";

/// The roughness a finish asks for, in µm Ra: `Ra 1.6`, `Ra1.6 µm`, `1.6`, `Ra 0,8`. None for a
/// finish stated otherwise (`Rz 6.3`, `N7`, a note in words).
pub(crate) fn ra(finish: &str) -> Option<f64> {
    let text = finish.trim().trim_start_matches('√').trim();
    let lower = text.to_lowercase();
    if lower.contains("rz") || lower.contains("rmax") || lower.starts_with('n') { return None }
    let rest = lower.strip_prefix("ra").unwrap_or(&lower).trim_start_matches([' ', '=', ':']);
    let number: String = rest.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ',').collect();
    let after = rest[number.len()..].trim();
    if !(after.is_empty() || ["µm", "um", "μm", "micron", "microns", "ra"].contains(&after)) { return None }
    number.replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.)
}

/// The Ra the shop states the tool leaves, in µm.
pub(crate) fn stated(library: &Value, tool: &str) -> Option<f64> {
    library["tools"].as_array()?.iter().find(|t| t["id"] == tool)?["finish_ra_um"].as_f64()
}

/// `Ra 1.6`, as a stated finish is written back.
pub(crate) fn words(ra: f64) -> String {
    format!("Ra {}", display_position(ra))
}

/// The holes each face-specific finish asks for, and its Ra: the finest asked of each hole.
fn asked(trace: &Trace) -> Vec<(String, f64)> {
    let mut out: Vec<(String, f64)> = vec![];
    for d in &trace.decisions {
        let Some(detail) = d.get("face_finish").filter(|_| d.get("superseded_by").is_none()) else { continue };
        let Some(required) = detail["finish"].as_str().and_then(ra) else { continue };
        for hole in detail["holes"].as_array().into_iter().flatten().filter_map(|h| h["id"].as_str()) {
            match out.iter_mut().find(|(h, _)| h == hole) {
                Some((_, r)) => *r = r.min(required),
                None => out.push((hole.to_string(), required)),
            }
        }
    }
    out
}

/// Reams the through holes a finish asks more of than a drill of their size is stated to leave,
/// where a reamer of their size is stated to leave it: one ream for the holes drilled together,
/// after their drilling and counterbores, its fit the reamer's own, so that the holes are drilled
/// to its pilot. A hole already reamed or threaded is left as it is. Run before pilots are drilled.
pub(crate) fn ream_for_finish(plan: &mut Plan, library: &Value, trace: &mut Trace) {
    let asked = asked(trace);
    if asked.is_empty() { return }
    let tools: Vec<&Value> = library["tools"].as_array().into_iter().flatten().collect();
    let sized = |t: &Value, kind: &str, d: f64| t["type"] == kind && t["diameter"].as_f64().is_some_and(|x| (x - d).abs() <= 1e-6);
    for setup in &mut plan.setups {
        let mut i = 0;
        while i < setup.operations.len() {
            let Cut::Holes(holes) = setup.operations[i].cut.clone() else { i += 1; continue };
            let required = holes.features.iter().filter_map(|f| asked.iter().find(|(h, _)| h == f).map(|(_, r)| *r)).fold(f64::INFINITY, f64::min);
            let overlaps = |o: &Operation| o.cut.features().is_some_and(|fs| fs.iter().any(|f| holes.features.contains(f)));
            let done = setup.operations.iter().any(|o| matches!(o.cut, Cut::Ream(_) | Cut::Thread(_)) && overlaps(o));
            if !required.is_finite() || holes.bottom != "through" || done {
                i += 1;
                continue;
            }
            let d = holes.diameter;
            let drilled = tools.iter().any(|t| sized(t, "drill", d) && t["finish_ra_um"].as_f64().is_some_and(|f| f <= required + 1e-9));
            let reamer = tools.iter().filter(|t| sized(t, "reamer", d) && t["finish_ra_um"].as_f64().is_some_and(|f| f <= required + 1e-9))
                .min_by(|a, b| a["finish_ra_um"].as_f64().unwrap().total_cmp(&b["finish_ra_um"].as_f64().unwrap()));
            let (false, Some(reamer)) = (drilled, reamer) else { i += 1; continue };
            let ream = Ream { diameter: d, fit: reamer["fit"].as_str().unwrap_or_default().to_string(), top_z: holes.bore_top_z, bottom_z: holes.bottom_z,
                bottom: holes.bottom.clone(), centers: holes.centers.clone(), features: holes.features.clone(), exit_clear_mm: holes.exit_clear_mm };
            let named = if holes.features.len() == 1 { format!("the ⌀{} hole", display_position(d)) } else { format!("the {} ⌀{} holes", holes.features.len(), display_position(d)) };
            let leaves = words(reamer["finish_ra_um"].as_f64().unwrap());
            let no_drill = if tools.iter().any(|t| sized(t, "drill", d)) { format!("no ⌀{} drill is stated to leave it", display_position(d)) } else { format!("there is no ⌀{} drill", display_position(d)) };
            let says = format!("{named} in the {} setup {} reamed with {}, stated to leave {leaves}, for the {} {} faces need: {no_drill}; {} drilled to its pilot first",
                setup.id, if holes.features.len() == 1 { "is" } else { "are" }, reamer["id"].as_str().unwrap_or_default(), words(required),
                if holes.features.len() == 1 { "its" } else { "their" }, if holes.features.len() == 1 { "it is" } else { "they are" });
            let made = trace.decide(RULE, &format!("{}:ream", setup.id), "planned", &says, json!({"features": holes.features, "reamer": reamer["id"], "finish": {"needed_ra_um": required, "stated_ra_um": reamer["finish_ra_um"]}}));
            let mut because: Vec<String> = setup.operations[i].because.clone().unwrap_or_default().into_iter().take(2).collect();
            because.push(made);
            // After the holes' drilling and any counterbore on them: the reamed bore is the last cut in the hole.
            let after = (i..setup.operations.len()).filter(|&j| matches!(setup.operations[j].cut, Cut::Holes(_) | Cut::Counterbore(_)) && overlaps(&setup.operations[j])).max().unwrap_or(i);
            setup.operations.insert(after + 1, Operation { cut: Cut::Ream(ream), tool: None, tool_note: None, because: Some(because), iso14649: None, technology: None });
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finish_is_read_as_ra_in_micrometres() {
        for (text, ra_um) in [("Ra 1.6", Some(1.6)), ("Ra1.6 µm", Some(1.6)), ("1.6", Some(1.6)), ("Ra 0,8", Some(0.8)), ("√Ra 3.2", Some(3.2)), ("Ra = 0.4 um", Some(0.4))] {
            assert_eq!(ra(text), ra_um, "{text}");
        }
        for text in ["Rz 6.3", "N7", "ground", "Ra 1.6 max lapped", ""] {
            assert_eq!(ra(text), None, "{text}");
        }
    }
}
