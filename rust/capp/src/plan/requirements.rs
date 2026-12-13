//! What the drawing asks for that the plan does not do: one warning per requirement in Specify's
//! answers that no rule acts on. The material, threads, clearance holes and fits on reamed holes are acted on; datums
//! and how holes are located are choices, not requirements. Answers to questions specify-pmi did
//! not ask, given the other answers, write nothing on the drawing and are not warned of.

use super::*;

/// specify-pmi's answers that ask for nothing (its `NONE`, `GENERAL` and notes that say there is
/// nothing to note).
fn nothing(value: &str) -> bool {
    ["", "none", "general", "none (as machined)", "as machined", "no edge note"].contains(&value.trim().to_lowercase().as_str())
}

/// A hole, hole pattern or turned diameter in words (`the 4 ⌀4.4 holes`, `the ⌀10 hole`), and
/// the ids of the features it is: a pattern's member holes, else itself.
fn named(features: &[Value], id: &str) -> (String, Vec<String>) {
    let Some(feature) = features.iter().find(|f| f["id"] == id) else { return (id.to_string(), vec![id.to_string()]) };
    let members: Vec<String> = feature["members"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    let first = members.first().and_then(|m| features.iter().find(|f| f["id"] == m.as_str()));
    let Some(d) = feature["record"]["diameter"].as_f64().or_else(|| first.and_then(|f| f["record"]["diameter"].as_f64())) else {
        return (id.to_string(), vec![id.to_string()]);
    };
    let d = display_position(d);
    match (feature["family"].as_str(), members.len()) {
        (Some("holes"), _) => (format!("the ⌀{d} hole"), vec![id.to_string()]),
        (Some("hole_patterns"), n) if n > 0 => (format!("the {n} ⌀{d} holes"), members),
        _ => (format!("the ⌀{d} diameter"), vec![id.to_string()]),
    }
}

/// Warns, under `requirement.not_acted_on`, of each requirement the plan does not act on.
pub(super) fn not_acted_on(analysis: &Value, reamed: &HashSet<String>, trace: &mut Trace) {
    const RULE: &str = "requirement.not_acted_on";
    let answers = &super::answers::answers(analysis);
    let Some(all) = answers.as_object() else { return };
    let features: &[Value] = analysis["features"].as_array().map_or(&[], Vec::as_slice);
    let text = |key: &str| answers[key].as_str().filter(|v| !nothing(v));
    // specify-pmi asks no datum flatness or control, position or runout under "± dimensions",
    // and no ± location under "position tolerances"; callers keep both modes' answers.
    let locating = answers["part.locating"].as_str().unwrap_or("").trim().to_lowercase();
    let plus_minus = locating == "± dimensions";
    for (key, what, not) in [
        ("part.general_tolerance", "general tolerance", "not checked"),
        ("part.surface_finish", "surface finish", "not checked"),
        ("part.edges", "edge note", "not planned (break edges by hand)"),
        ("part.coating", "coating", "not planned"),
        ("part.heat_treatment", "heat treatment", "not planned"),
    ] {
        if let Some(value) = text(key) {
            let value = if key == "part.edges" { format!("\"{value}\"") } else { value.to_string() };
            trace.warn(RULE, "part", format!("{what} {value}: {not}"), json!({"requirements": [key]}));
        }
    }
    for note in answers["part.notes"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|n| !nothing(n)) {
        trace.warn(RULE, "part", format!("note \"{note}\": not acted on"), json!({"requirements": ["part.notes"]}));
    }
    for letter in "ABCDEFGH".chars() {
        let faces: Vec<String> = answers[format!("datum.{letter}")].as_array().into_iter().flatten().map(Value::to_string).collect();
        let on = if faces.is_empty() { format!("datum {letter}") } else { format!("datum {letter} (face {})", faces.join(", ")) };
        let key = format!("datum.{letter}.flatness");
        if let Some(value) = text(&key).filter(|_| !plus_minus) {
            trace.warn(RULE, &format!("datum {letter}"), format!("flatness {value} on {on}: not checked"), json!({"requirements": [key]}));
        }
        let key = format!("datum.{letter}.control");
        if let Some(value) = text(&key).filter(|_| !plus_minus) {
            // specify-pmi writes the control it chose (perpendicularity or position) on the
            // datum's faces; its answer does not say which.
            let kind = analysis["characteristics"].as_array().into_iter().flatten()
                .find(|c| c["kind"] == "geometric_tolerance" && c["type"] != "Flatness" && !faces.is_empty()
                    && c["faces"].as_array().is_some_and(|f| f.iter().map(Value::to_string).eq(faces.iter().cloned())))
                .and_then(|c| c["type"].as_str())
                .map_or("control".to_string(), str::to_lowercase);
            trace.warn(RULE, &format!("datum {letter}"), format!("{kind} {value} on {on}: not checked"), json!({"requirements": [key]}));
        }
    }
    // Fits, threads and knurls on holes and turned diameters.
    for (key, value) in all {
        let Some(value) = value.as_str().filter(|v| !nothing(v)) else { continue };
        let (target, on_hole) = match (key.strip_prefix("hole.function:"), key.strip_prefix("diameter.fit:")) {
            (Some(t), _) => (t, true),
            (_, Some(t)) => (t, false),
            _ => continue,
        };
        let (kind, spec) = value.split_once(':').unwrap_or(("fit", value));
        let (mut on, mut ids) = named(features, target);
        // Reamed holes are acted on (resolving the tools warns instead when they cannot be):
        // the warning names only the holes of a pattern that are not.
        if kind == "fit" && on_hole && ids.iter().any(|id| reamed.contains(id)) {
            ids.retain(|id| !reamed.contains(id));
            if ids.is_empty() { continue; }
            let blind = if ids.len() == 1 { "hole" } else { "holes" };
            on = format!("{on} ({} {blind} blind or threaded, so not reamed: {})", ids.len(), ids.join(", "));
        }
        let says = match kind {
            // Acted on: threaded, or cut to the drawn clearance size.
            "tapped" | "clearance" if on_hole => continue,
            "fit" if on_hole => format!("fit {spec} on {on}: not held: cut to the drawn size with no finishing pass, ream or bore"),
            "fit" => format!("fit {spec} on {on}: not held: no finishing pass is planned"),
            _ => format!("{kind} {spec} on {on}: not planned"),
        };
        // Subject the part, not the hole: a hole's warning would be borrowed by every operation on
        // it, its spot drill included.
        trace.warn(RULE, "part", says, json!({"features": ids, "requirements": [key]}));
    }
    // Position, ± location and runout tolerances: one warning each, listing where. The page
    // would put every operation on those features before it, so it names none.
    for (prefix, what, sign) in [("hole.position:", "position", "⌀"), ("hole.location:", "location", ""), ("diameter.runout:", "runout", "")] {
        let unasked = if prefix == "hole.location:" { locating == "position tolerances" } else { plus_minus };
        if unasked {
            continue;
        }
        let (mut listed, mut keys) = (vec![], vec![]);
        for (key, value) in all {
            let (Some(target), Some(value)) = (key.strip_prefix(prefix), value.as_str().filter(|v| !nothing(v))) else { continue };
            let function = answers[format!("hole.function:{target}")].as_str();
            // specify-pmi asks no position of a hole whose function is general, and writes none
            // (its write report lists such an answer as not written).
            if prefix == "hole.position:" && function.is_some_and(nothing) {
                continue;
            }
            let purpose = function.filter(|f| !nothing(f)).map_or(String::new(), |f| format!(" ({})", f.replacen(':', " ", 1)));
            listed.push(format!("{sign}{value} on {}{purpose}", named(features, target).0));
            keys.push(key.as_str());
        }
        if !listed.is_empty() {
            trace.warn(RULE, "part", format!("{what} not checked: {}", listed.join("; ")), json!({"requirements": keys}));
        }
    }
    // Requirements added in Specify beyond its questions.
    for (key, extra) in all.iter().filter(|(k, v)| k.starts_with("extra.") && v.is_object()) {
        let kind = extra["kind"].as_str().unwrap_or("requirement");
        let faces: Vec<String> = extra["faces"].as_array().into_iter().flatten().map(Value::to_string).collect();
        trace.warn(RULE, "part", format!("{kind} on face {}: not checked", faces.join(", ")), json!({"requirements": [key]}));
    }
}

/// A plane's outward normal as words, when it lies along an axis (`+Y`), else `inclined`.
fn facing_word(normal: &[f64]) -> String {
    for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
        if normal.len() == 3 && (normal[i].abs() - 1.).abs() < 1e-6 {
            return format!("{}{axis}", if normal[i] > 0. { "+" } else { "−" });
        }
    }
    "inclined".into()
}

/// `0, 1 and 4`.
pub(crate) fn listed(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Surface finishes the file's PMI states on particular faces (notes of type `surface finish`
/// that no question row takes as the part's own finish): one warning each, naming the holes and
/// faces it is on. Its `face_finish` detail keeps those faces' geometry, so that once the tools
/// are resolved the warning can also say what cuts them (`settle::describe_face_finishes`).
pub(super) fn face_finishes(analysis: &Value, trace: &mut Trace) {
    // Items a question row answers (the part's general finish among them) are warned of there.
    let answered: HashSet<u64> = analysis["table"]["rows"].as_array().into_iter().flatten()
        .flat_map(|r| r["requirements"].as_array().into_iter().flatten())
        .filter_map(|r| r["number"].as_str()?.trim_start_matches('#').parse().ok()).collect();
    let features: Vec<&Value> = analysis["features"].as_array().into_iter().flatten().collect();
    let faces_of = |f: &Value| -> Vec<u64> { f["faces"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect() };
    for item in analysis["existing"].as_array().into_iter().flatten() {
        if item["kind"] != "note" || item["type"] != "surface finish" || item["number"].as_u64().is_some_and(|n| answered.contains(&n)) {
            continue;
        }
        let on = faces_of(item);
        let Some(finish) = item["finish"].as_str().or(item["text"].as_str()).map(|f| f.trim().trim_start_matches('√').trim()).filter(|f| !f.is_empty() && !on.is_empty()) else { continue };
        let hole_features: Vec<&&Value> = features.iter().filter(|f| f["family"] == "holes" && !faces_of(f).is_empty()).collect();
        let diameter = |h: &Value| h["record"]["diameter"].as_f64().map_or("—".into(), display_position);
        // Holes all of whose faces carry the finish; the faces left are named one by one.
        let holes: Vec<&&Value> = hole_features.iter().copied().filter(|f| faces_of(f).iter().all(|x| on.contains(x))).collect();
        let in_holes: HashSet<u64> = holes.iter().flat_map(|h| faces_of(h)).collect();
        let mut parts = vec![];
        if let Some(first) = holes.first() {
            let d = diameter(first);
            let same = holes.iter().all(|h| h["record"]["diameter"] == first["record"]["diameter"]);
            let what = match (holes.len(), same) {
                (1, _) => format!("the ⌀{d} hole"),
                (n, true) => format!("the {n} ⌀{d} holes"),
                (n, false) => format!("{n} holes"),
            };
            let mut faces: Vec<u64> = in_holes.iter().copied().collect();
            faces.sort_unstable();
            parts.push(format!("{what} (face{} {})", if faces.len() == 1 { "" } else { "s" }, listed(&faces.iter().map(u64::to_string).collect::<Vec<_>>())));
        }
        let (mut planes, mut in_part, mut others) = (vec![], vec![], vec![]);
        for face in on.iter().filter(|x| !in_holes.contains(x)) {
            let record = analysis["faces"].as_array().and_then(|all| all.iter().find(|f| f["id"].as_u64() == Some(*face)));
            // A face of a hole the note does not wholly cover.
            if let Some(hole) = hole_features.iter().find(|h| faces_of(h).contains(face)) {
                parts.push(format!("face {face} (part of the ⌀{} hole)", diameter(hole)));
                let bore = hole["record"]["bore_faces"].as_array().is_some_and(|b| b.iter().any(|x| x.as_u64() == Some(*face)));
                in_part.push(json!({"face": face, "hole": hole["id"], "diameter": hole["record"]["diameter"], "bore": bore}));
                continue;
            }
            match record.filter(|f| f["kind"] == "plane") {
                Some(f) => {
                    // The outward normal and centroid, as every other planner path reads a face.
                    let normal = if f["direction"].is_array() { &f["direction"] } else { &f["plane"]["normal"] };
                    let point = if f["centroid"].is_array() { &f["centroid"] } else { &f["plane"]["point"] };
                    let n: Vec<f64> = normal.as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
                    let area = f["area"].as_f64().map_or(String::new(), |a| format!(", {} mm²", a.round()));
                    parts.push(format!("face {face} ({} plane{area})", facing_word(&n)));
                    planes.push(json!({"face": face, "normal": normal, "point": point}));
                }
                None => {
                    parts.push(format!("face {face}"));
                    others.push(*face);
                }
            }
        }
        let base = format!("surface finish {finish} on {}", listed(&parts));
        let ids: Vec<&str> = holes.iter().filter_map(|h| h["id"].as_str()).collect();
        let named: Vec<Value> = holes.iter().map(|h| json!({"id": h["id"], "diameter": h["record"]["diameter"]})).collect();
        let requirements: Vec<String> = item["number"].as_u64().map(|n| format!("pmi:#{n}")).into_iter().collect();
        trace.warn("requirement.not_acted_on", "part", format!("{base}: not checked"), json!({
            "features": ids, "requirements": requirements,
            "face_finish": {"base": base, "finish": finish, "holes": named, "hole_faces": in_part, "planes": planes, "faces": others},
        }));
    }
}

/// Each position tolerance the file's PMI states with datums, for `setup.tolerance_across_setups`:
/// the faces it is on and its datums' faces, each with the feature that contains it or, for a
/// plane, its position, so that once the plan is finished the setups that cut them can be found
/// (`across_setups::check`). Recorded as a planned decision; the check supersedes it.
pub(super) fn positions_across_setups(analysis: &Value, trace: &mut Trace) {
    let existing: Vec<&Value> = analysis["existing"].as_array().into_iter().flatten().collect();
    let features: Vec<&Value> = analysis["features"].as_array().into_iter().flatten().filter(|f| f["family"] != "hole_patterns").collect();
    let faces_of = |v: &Value| -> Vec<u64> { v["faces"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect() };
    // Families an operation names first; fillets, blends and the like last.
    let rank = |family: &str| ["holes", "slots", "pockets", "v_channels", "step_levels", "section_recesses"].iter().position(|f| *f == family).unwrap_or(9);
    let refer = |face: u64| -> Value {
        let mut owners: Vec<&&Value> = features.iter().filter(|f| faces_of(f).contains(&face)).collect();
        owners.sort_by_key(|f| rank(f["family"].as_str().unwrap_or_default()));
        let owners: Vec<Value> = owners.iter().map(|f| json!({"id": f["id"], "family": f["family"], "diameter": f["record"]["diameter"]})).collect();
        let mut out = json!({"face": face, "features": owners});
        if let Some(f) = analysis["faces"].as_array().and_then(|all| all.iter().find(|f| f["id"].as_u64() == Some(face))).filter(|f| f["kind"] == "plane") {
            out["normal"] = if f["direction"].is_array() { f["direction"].clone() } else { f["plane"]["normal"].clone() };
            out["point"] = if f["centroid"].is_array() { f["centroid"].clone() } else { f["plane"]["point"].clone() };
        }
        out
    };
    for item in existing.iter().filter(|i| i["kind"] == "geometric_tolerance" && i["type"] == "Position") {
        let (Some(value), Some(datums)) = (item["value"].as_f64().filter(|v| *v > 0.), item["datums"].as_array().filter(|d| !d.is_empty())) else { continue };
        let letters: Vec<&str> = datums.iter().filter_map(Value::as_str).collect();
        let datum_faces: Vec<Value> = letters.iter().map(|letter| {
            let faces = existing.iter().find(|i| i["kind"] == "datum" && i["type"] == *letter).map(|d| faces_of(d)).unwrap_or_default();
            json!({"letter": letter, "faces": faces.iter().map(|f| refer(*f)).collect::<Vec<_>>()})
        }).collect();
        let on: Vec<Value> = faces_of(item).into_iter().map(refer).collect();
        if on.is_empty() { continue }
        let sign = if item["diametral"] == true { "⌀" } else { "" };
        let base = format!("position {sign}{} to {}", display_position(value), letters.join(" "));
        let requirements: Vec<String> = item["number"].as_u64().map(|n| format!("pmi:#{n}")).into_iter().collect();
        let mut ids: Vec<&str> = on.iter().filter_map(|f| f["features"][0]["id"].as_str()).collect();
        ids.dedup();
        trace.decide("setup.tolerance_across_setups", "part", "planned", &format!("{base}: whether it and its datums are cut in one setup is checked once the tools are chosen"), json!({
            "features": ids, "requirements": requirements,
            "tolerance": {"base": base, "value": value, "on": on, "datums": datum_faces},
        }));
    }
}
