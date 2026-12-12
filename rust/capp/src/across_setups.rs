//! A position tolerance whose feature and datums are cut in different setups relies on the re-zero
//! between them (`setup.tolerance_across_setups`, #184). Each tolerance the plan recorded
//! (`plan/requirements.rs positions_across_setups`) is checked once the tools are chosen: which
//! setups cut its features and its datums' faces, and, where that is more than one, whether the
//! re-zero the shop states for the machine (`setup_repeatability_mm`) is within what the
//! tolerance allows. A split is warned of; the plan is not changed.
use crate::model::{Cut, Plan};
use crate::plan::display_position as dp;
use crate::trace::Trace;
use serde_json::{Value, json};

const RULE: &str = "setup.tolerance_across_setups";

pub(crate) fn check(plan: &Plan, library: &Value, trace: &mut Trace) {
    let repeat = crate::machines::mill(library).and_then(|m| m["setup_repeatability_mm"].as_f64()).filter(|r| *r > 0.);
    let cited = crate::trace::cite(RULE);
    for n in 0..trace.decisions.len() {
        let d = &trace.decisions[n];
        if d["rule"] != cited.as_str() || d["outcome"] != "planned" || d.get("superseded_by").is_some() { continue }
        let Some(tolerance) = d.get("tolerance").cloned() else { continue };
        let (features, requirements) = (d["features"].clone(), d["requirements"].clone());
        let base = tolerance["base"].as_str().unwrap_or_default().to_string();
        let value = tolerance["value"].as_f64().unwrap_or_default();
        // Each face with the setups that cut it: the tolerance's own (named together per setup),
        // then its datums'.
        let mut own: Vec<(&Value, Vec<String>)> = vec![];
        let mut cut: Vec<(String, Vec<String>)> = vec![];
        let mut uncut: Vec<String> = vec![];
        let on: Vec<&Value> = tolerance["on"].as_array().into_iter().flatten().collect();
        for face in &on {
            match setups_cutting(plan, face) {
                Some(s) if !s.is_empty() => own.push((face, s)),
                Some(_) => uncut.push(format!("{} is not cut", own_name(face))),
                None => uncut.push(format!("where {} is cut is not worked out", own_name(face))),
            }
        }
        for datum in tolerance["datums"].as_array().into_iter().flatten() {
            let letter = datum["letter"].as_str().unwrap_or("?");
            let faces: Vec<&Value> = datum["faces"].as_array().into_iter().flatten().collect();
            if faces.is_empty() { uncut.push(format!("datum {letter} names no face")); }
            for face in faces {
                let name = format!("datum {letter} (face {})", face["face"]);
                match setups_cutting(plan, face) {
                    Some(s) if !s.is_empty() => cut.push((name, s)),
                    Some(_) => uncut.push(format!("{name} is not cut, so it is not checked")),
                    None => uncut.push(format!("where {name} is cut is not worked out")),
                }
            }
        }
        let mut setups: Vec<String> = own.iter().flat_map(|(_, s)| s.clone()).chain(cut.iter().flat_map(|(_, s)| s.clone())).collect();
        setups.sort_by_key(|s| plan.setups.iter().position(|x| &x.id == s));
        setups.dedup();
        let note = if uncut.is_empty() { String::new() } else { format!("; {}", uncut.join("; ")) };
        let what = what_cut(&on);
        let (outcome, says) = match setups.as_slice() {
            [] => ("checked", format!("{base} on {what}: none of it is cut{note}")),
            [one] => ("checked", format!("{base} on {what}: cut in the {one} setup with its datums{note}")),
            many => {
                let allowed = value / 2.;
                let where_cut: Vec<String> = setups.iter().map(|s| {
                    let mine: Vec<&Value> = own.iter().filter(|(_, ss)| ss.contains(s)).map(|(f, _)| *f).collect();
                    // All of it here: named shortly, as the sentence already said what it is.
                    let holes = on.iter().all(|f| f["feature"].as_str().is_some_and(|x| x.starts_with("holes:")));
                    let short = match (mine.len() == on.len() && holes, on.len()) { (true, 1) => Some("the hole".to_string()), (true, _) => Some("the holes".into()), _ => None };
                    let names: Vec<String> = (!mine.is_empty()).then(|| short.unwrap_or_else(|| what_cut(&mine))).into_iter()
                        .chain(cut.iter().filter(|(_, ss)| ss.contains(s)).map(|(n, _)| n.clone())).collect();
                    format!("{} in the {s} setup", crate::plan::listed(&names))
                }).collect();
                let count = match many.len() { 2 => "two".to_string(), 3 => "three".into(), 4 => "four".into(), n => n.to_string() };
                let split = format!("{base} on {what}: {}, so it relies on the re-zero between the {count} setups", where_cut.join(", "));
                match repeat {
                    None => ("warning", format!("{split}; the machine states no setup_repeatability_mm, so whether a re-zero holds the {} mm off true position it allows is not checked{note}", dp(allowed))),
                    Some(r) if r > allowed + 1e-9 => ("warning", format!("{split}; a re-zero holds {} mm, more than the {} mm off true position it allows: cut them in one setup, or check the position after{note}", dp(r), dp(allowed))),
                    Some(r) => ("checked", format!("{split}; a re-zero holds {} mm, within the {} mm off true position it allows{note}", dp(r), dp(allowed))),
                }
            }
        };
        let detail = json!({"features": features, "requirements": requirements, "setups": setups});
        let id = if outcome == "warning" { trace.warn(RULE, "part", says, detail) } else { trace.decide(RULE, "part", outcome, &says, detail) };
        trace.decisions[n]["superseded_by"] = json!(id);
    }
}

/// The setups whose tooled passes cut a face: its feature's operations (spot drilling and edge
/// chamfers aside), or the pass that faces or finishes a plane. `None` when it is neither.
fn setups_cutting(plan: &Plan, face: &Value) -> Option<Vec<String>> {
    if let Some(feature) = face["feature"].as_str() {
        return Some(plan.setups.iter().filter(|s| s.operations.iter().any(|o| o.tool.clone().flatten().is_some()
            && !matches!(o.cut, Cut::SpotDrill(_) | Cut::EdgeChamfer(_))
            && o.cut.features().is_some_and(|fs| fs.iter().any(|f| f == feature)))).map(|s| s.id.clone()).collect());
    }
    let v = |key: &str| -> Option<[f64; 3]> { let a = face[key].as_array()?; Some([a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?]) };
    let (normal, point) = (v("normal")?, v("point")?);
    let n = face["face"].as_u64().unwrap_or_default();
    Some(crate::settle::plane_cut_by(plan, n, normal, point).map(|(s, _)| s).into_iter().collect())
}

/// A toleranced face by name: `the ⌀4.2 hole (face 9)`, or `face 3`.
fn own_name(face: &Value) -> String {
    match (face["feature"].as_str(), face["diameter"].as_f64()) {
        (Some(f), Some(d)) if f.starts_with("holes:") => format!("the ⌀{} hole (face {})", dp(d), face["face"]),
        (Some(f), _) => format!("{f} (face {})", face["face"]),
        _ => format!("face {}", face["face"]),
    }
}

/// What the tolerance is on, in a few words: `the ⌀4.2 hole (face 9)`, `6 holes (faces 6, 7 …)`.
fn what_cut(on: &[&Value]) -> String {
    let faces: Vec<String> = on.iter().map(|f| f["face"].to_string()).collect();
    match on {
        [one] => own_name(one),
        _ if on.iter().all(|f| f["feature"].as_str().is_some_and(|x| x.starts_with("holes:"))) => {
            let same = on.iter().all(|f| f["diameter"] == on[0]["diameter"]);
            let size = on[0]["diameter"].as_f64().filter(|_| same).map_or(String::new(), |d| format!("⌀{} ", dp(d)));
            format!("the {} {size}holes (faces {})", on.len(), crate::plan::listed(&faces))
        }
        _ => format!("faces {}", crate::plan::listed(&faces)),
    }
}
