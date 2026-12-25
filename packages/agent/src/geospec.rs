//! Tessera-side GeoSpec subset: a JSON document of geometry test cases (a shape spec plus
//! expected volume/area/face/edge counts and bounding box) with strict validation, automatic
//! repair of common authoring mistakes, and metric comparison used by the `test_model` tool.
//!
//! Tau's `geospec` is a TypeScript test framework; this module is the in-boundary equivalent for
//! Tessera's project model and is not a line-for-line port.
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use tessera_geometry::{ModelDefinition, ShapeSpec};

pub const MAX_CASES: usize = 64;
pub const DEFAULT_TOLERANCE: f64 = 0.01;

#[derive(Clone, Debug, PartialEq)]
pub struct Expectation {
    pub volume: Option<f64>,
    pub area: Option<f64>,
    pub faces: Option<usize>,
    pub edges: Option<usize>,
    pub bbox_min: Option<[f64; 3]>,
    pub bbox_max: Option<[f64; 3]>,
    /// Relative tolerance for volume/area/bbox comparisons.
    pub tolerance: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GeoSpecCase {
    pub name: String,
    pub shape: ShapeSpec,
    pub expect: Expectation,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GeoSpec {
    pub name: String,
    pub cases: Vec<GeoSpecCase>,
}

/// Actual model metrics compared against an [`Expectation`].
#[derive(Clone, Debug, PartialEq)]
pub struct Metrics {
    pub volume: f64,
    pub area: f64,
    pub faces: usize,
    pub edges: usize,
    pub bbox_min: [f64; 3],
    pub bbox_max: [f64; 3],
}

fn numeric(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn vec3(value: &Value) -> Option<[f64; 3]> {
    let array = value.as_array()?;
    if array.len() != 3 {
        return None;
    }
    Some([numeric(&array[0])?, numeric(&array[1])?, numeric(&array[2])?])
}

/// Applies mechanical repairs to a raw GeoSpec document and returns the list of repairs made:
/// - missing `version` -> 1, missing/blank `name` -> "GeoSpec"
/// - missing case names -> `case-N`, duplicate names -> suffixed `-2`, `-3`, ...
/// - string numbers in `expect` -> numbers, missing/invalid `tolerance` -> 0.01
/// - shape `kind` case/whitespace normalized (`"Box "` -> `"box"`), `loft.ruled` defaulted
/// - missing `expect` -> empty expectation object
pub fn repair(document: &Value) -> (Value, Vec<String>) {
    let mut repairs = Vec::new();
    let mut doc = document.clone();
    let Some(root) = doc.as_object_mut() else {
        return (doc, repairs);
    };
    if !root.contains_key("version") {
        root.insert("version".into(), json!(1));
        repairs.push("added missing version = 1".into());
    }
    if root.get("name").and_then(Value::as_str).map(str::trim).unwrap_or("").is_empty() {
        root.insert("name".into(), json!("GeoSpec"));
        repairs.push("added missing name".into());
    }
    let mut seen = BTreeSet::new();
    if let Some(cases) = root.get_mut("cases").and_then(Value::as_array_mut) {
        for (index, case) in cases.iter_mut().enumerate() {
            let Some(object) = case.as_object_mut() else { continue };
            let original_name = object.get("name").and_then(Value::as_str).map(str::trim).unwrap_or("").to_owned();
            let mut name = if original_name.is_empty() {
                repairs.push(format!("cases[{index}]: added missing name"));
                format!("case-{}", index + 1)
            } else {
                original_name
            };
            if seen.contains(&name) {
                let mut suffix = 2;
                while seen.contains(&format!("{name}-{suffix}")) {
                    suffix += 1;
                }
                let renamed = format!("{name}-{suffix}");
                repairs.push(format!("cases[{index}]: renamed duplicate case {name} to {renamed}"));
                name = renamed;
            }
            seen.insert(name.clone());
            object.insert("name".into(), json!(name));
            if let Some(shape) = object.get_mut("shape").and_then(Value::as_object_mut) {
                let mut converted = Vec::new();
                for (key, value) in shape.iter_mut() {
                    if key != "kind" {
                        repair_numbers(value, &mut converted);
                    }
                }
                for key in converted {
                    repairs.push(format!("cases[{index}]: converted shape.{key} to a number"));
                }
                if let Some(kind) = shape.get("kind").and_then(Value::as_str).map(str::to_owned) {
                    let normalized = kind.trim().to_ascii_lowercase();
                    if normalized != kind {
                        shape.insert("kind".into(), json!(normalized));
                        repairs.push(format!("cases[{index}]: normalized shape kind {kind:?} -> {normalized:?}"));
                    }
                    if normalized == "loft" && !shape.contains_key("ruled") {
                        shape.insert("ruled".into(), json!(false));
                        repairs.push(format!("cases[{index}]: defaulted loft.ruled = false"));
                    }
                }
            }
            match object.get_mut("expect") {
                None => {
                    object.insert("expect".into(), json!({}));
                    repairs.push(format!("cases[{index}]: added empty expect object"));
                }
                Some(Value::Object(expect)) => {
                    for key in ["volume", "area", "tolerance"] {
                        if let Some(value) = expect.get(key).cloned() {
                            if let Some(number) = numeric(&value) {
                                if !value.is_number() {
                                    expect.insert(key.into(), json!(number));
                                    repairs.push(format!("cases[{index}]: converted expect.{key} to a number"));
                                }
                            }
                        }
                    }
                    for key in ["bbox_min", "bbox_max"] {
                        if let Some(value) = expect.get(key).cloned() {
                            if let Some(vector) = vec3(&value) {
                                if !value.is_array() || value.as_array().is_some_and(|a| a.iter().any(|v| !v.is_number())) {
                                    expect.insert(key.into(), json!(vector));
                                    repairs.push(format!("cases[{index}]: converted expect.{key} to numbers"));
                                }
                            }
                        }
                    }
                    let tolerance = expect.get("tolerance").and_then(numeric);
                    if tolerance.is_none_or(|t| !t.is_finite() || t <= 0.0) {
                        if expect.contains_key("tolerance") {
                            repairs.push(format!("cases[{index}]: replaced invalid expect.tolerance with {DEFAULT_TOLERANCE}"));
                        }
                        expect.insert("tolerance".into(), json!(DEFAULT_TOLERANCE));
                    }
                }
                Some(_) => {}
            }
        }
    }
    (doc, repairs)
}

/// Recursively converts numeric strings inside a shape spec (e.g. `"length": "10"`) to numbers.
fn repair_numbers(value: &mut Value, converted: &mut Vec<String>) {
    match value {
        Value::String(text) => {
            if let Ok(number) = text.trim().parse::<f64>() {
                if number.is_finite() {
                    *value = json!(number);
                    converted.push("value".into());
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                repair_numbers(item, converted);
            }
        }
        Value::Object(map) => {
            for item in map.values_mut() {
                repair_numbers(item, converted);
            }
        }
        _ => {}
    }
}

fn parse_expectation(object: &Map<String, Value>) -> Result<Expectation, String> {
    let volume = match object.get("volume") {
        None | Some(Value::Null) => None,
        Some(value) => Some(numeric(value).filter(|v| v.is_finite() && *v >= 0.0).ok_or("expect.volume must be a non-negative number")?),
    };
    let area = match object.get("area") {
        None | Some(Value::Null) => None,
        Some(value) => Some(numeric(value).filter(|v| v.is_finite() && *v >= 0.0).ok_or("expect.area must be a non-negative number")?),
    };
    let count = |key: &str| -> Result<Option<usize>, String> {
        match object.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(value) => value
                .as_u64()
                .filter(|v| *v <= 1_000_000)
                .map(|v| Some(v as usize))
                .ok_or_else(|| format!("expect.{key} must be a non-negative integer")),
        }
    };
    let vector = |key: &str| -> Result<Option<[f64; 3]>, String> {
        match object.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(value) => vec3(value)
                .filter(|v| v.iter().all(|x| x.is_finite()))
                .map(Some)
                .ok_or_else(|| format!("expect.{key} must be [x, y, z] numbers")),
        }
    };
    let tolerance = match object.get("tolerance") {
        None | Some(Value::Null) => DEFAULT_TOLERANCE,
        Some(value) => numeric(value).filter(|v| v.is_finite() && *v > 0.0 && *v <= 1.0).ok_or("expect.tolerance must be in (0, 1]")?,
    };
    Ok(Expectation {
        volume,
        area,
        faces: count("faces")?,
        edges: count("edges")?,
        bbox_min: vector("bbox_min")?,
        bbox_max: vector("bbox_max")?,
        tolerance,
    })
}

/// Strict validation of a (possibly repaired) GeoSpec document.
pub fn validate(document: &Value) -> Result<GeoSpec, Vec<String>> {
    let mut errors = Vec::new();
    let Some(root) = document.as_object() else {
        return Err(vec!["GeoSpec must be a JSON object".into()]);
    };
    match root.get("version") {
        Some(Value::Number(n)) if n.as_u64() == Some(1) => {}
        Some(other) => errors.push(format!("version must be 1 (found {other})")),
        None => errors.push("missing version".into()),
    }
    let name = match root.get("name") {
        Some(Value::String(name)) if !name.trim().is_empty() && name.len() <= 120 => name.trim().to_owned(),
        Some(_) => {
            errors.push("name must be a non-empty string up to 120 characters".into());
            String::new()
        }
        None => {
            errors.push("missing name".into());
            String::new()
        }
    };
    let mut cases = Vec::new();
    match root.get("cases").and_then(Value::as_array) {
        None => errors.push("cases must be an array".into()),
        Some(list) if list.is_empty() => errors.push("cases must not be empty".into()),
        Some(list) if list.len() > MAX_CASES => errors.push(format!("at most {MAX_CASES} cases are allowed")),
        Some(list) => {
            let mut seen = BTreeSet::new();
            for (index, raw) in list.iter().enumerate() {
                let Some(object) = raw.as_object() else {
                    errors.push(format!("cases[{index}] must be an object"));
                    continue;
                };
                let case_name = match object.get("name") {
                    Some(Value::String(name)) if !name.trim().is_empty() && name.len() <= 120 => name.trim().to_owned(),
                    _ => {
                        errors.push(format!("cases[{index}].name must be a non-empty string"));
                        continue;
                    }
                };
                if !seen.insert(case_name.clone()) {
                    errors.push(format!("cases[{index}].name {case_name:?} is duplicated"));
                }
                let shape_value = object.get("shape").cloned().unwrap_or(Value::Null);
                let shape = match serde_json::from_value::<ShapeSpec>(shape_value) {
                    Ok(shape) => {
                        let model = ModelDefinition { name: case_name.clone(), units: "mm".into(), shape: shape.clone(), tessellation: Default::default() };
                        match model.validate() {
                            Ok(()) => Some(shape),
                            Err(error) => {
                                errors.push(format!("cases[{index}].shape: {error}"));
                                None
                            }
                        }
                    }
                    Err(error) => {
                        errors.push(format!("cases[{index}].shape is not a valid shape spec: {error}"));
                        None
                    }
                };
                let expect = match object.get("expect").and_then(Value::as_object) {
                    Some(expect) => match parse_expectation(expect) {
                        Ok(expectation) => {
                            if expectation.volume.is_none()
                                && expectation.area.is_none()
                                && expectation.faces.is_none()
                                && expectation.edges.is_none()
                                && expectation.bbox_min.is_none()
                                && expectation.bbox_max.is_none()
                            {
                                errors.push(format!("cases[{index}].expect must assert at least one metric"));
                            }
                            expectation
                        }
                        Err(error) => {
                            errors.push(format!("cases[{index}].{error}"));
                            Expectation { volume: None, area: None, faces: None, edges: None, bbox_min: None, bbox_max: None, tolerance: DEFAULT_TOLERANCE }
                        }
                    },
                    None => {
                        errors.push(format!("cases[{index}].expect must be an object"));
                        Expectation { volume: None, area: None, faces: None, edges: None, bbox_min: None, bbox_max: None, tolerance: DEFAULT_TOLERANCE }
                    }
                };
                if let Some(shape) = shape {
                    cases.push(GeoSpecCase { name: case_name, shape, expect });
                }
            }
        }
    }
    if errors.is_empty() {
        Ok(GeoSpec { name, cases })
    } else {
        Err(errors)
    }
}

/// Repairs a document and validates the result, reporting which repairs were applied.
pub fn validate_and_repair(document: &Value) -> Result<(GeoSpec, Vec<String>), Vec<String>> {
    let (repaired, repairs) = repair(document);
    match validate(&repaired) {
        Ok(spec) => Ok((spec, repairs)),
        Err(mut errors) => {
            errors.extend(repairs.into_iter().map(|r| format!("repair applied: {r}")));
            Err(errors)
        }
    }
}

/// Compares actual metrics against an expectation and returns human-readable failures.
pub fn compare(case: &GeoSpecCase, metrics: &Metrics) -> Vec<String> {
    let tolerance = case.expect.tolerance;
    let mut failures = Vec::new();
    let relative = |actual: f64, expected: f64| {
        let scale = expected.abs().max(actual.abs()).max(1e-9);
        (actual - expected).abs() / scale <= tolerance
    };
    if let Some(expected) = case.expect.volume {
        if !relative(metrics.volume, expected) {
            failures.push(format!("volume: expected {expected}, got {}", metrics.volume));
        }
    }
    if let Some(expected) = case.expect.area {
        if !relative(metrics.area, expected) {
            failures.push(format!("area: expected {expected}, got {}", metrics.area));
        }
    }
    if let Some(expected) = case.expect.faces {
        if metrics.faces != expected {
            failures.push(format!("faces: expected {expected}, got {}", metrics.faces));
        }
    }
    if let Some(expected) = case.expect.edges {
        if metrics.edges != expected {
            failures.push(format!("edges: expected {expected}, got {}", metrics.edges));
        }
    }
    for (label, expected, actual) in [
        ("bbox_min", case.expect.bbox_min, metrics.bbox_min),
        ("bbox_max", case.expect.bbox_max, metrics.bbox_max),
    ] {
        if let Some(expected) = expected {
            let ok = (0..3).all(|i| {
                let scale = expected[i].abs().max(actual[i].abs()).max(1e-9);
                (actual[i] - expected[i]).abs() / scale <= tolerance
            });
            if !ok {
                failures.push(format!("{label}: expected {expected:?}, got {actual:?}"));
            }
        }
    }
    failures
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_case() -> Value {
        json!({
            "version": 1,
            "name": "box checks",
            "cases": [{
                "name": "unit box",
                "shape": { "kind": "box", "length": 10, "width": 10, "height": 10 },
                "expect": { "volume": 1000, "faces": 6, "edges": 12, "bbox_min": [0, 0, 0], "bbox_max": [10, 10, 10] }
            }]
        })
    }

    #[test]
    fn validates_a_well_formed_spec() {
        let spec = validate(&box_case()).unwrap();
        assert_eq!(spec.name, "box checks");
        assert_eq!(spec.cases.len(), 1);
        assert_eq!(spec.cases[0].expect.volume, Some(1000.0));
        assert_eq!(spec.cases[0].expect.faces, Some(6));
        assert_eq!(spec.cases[0].expect.tolerance, DEFAULT_TOLERANCE);
    }

    #[test]
    fn reports_strict_validation_errors() {
        let errors = validate(&json!({
            "version": 2,
            "name": "",
            "cases": [
                { "name": "a", "shape": { "kind": "box", "length": -1, "width": 1, "height": 1 }, "expect": { "volume": 1 } },
                { "name": "a", "shape": { "kind": "sphere", "radius": 1 }, "expect": {} },
                { "name": "c", "shape": { "kind": "unknown" }, "expect": { "volume": 1 } }
            ]
        }))
        .unwrap_err();
        assert!(errors.iter().any(|e| e.contains("version must be 1")));
        assert!(errors.iter().any(|e| e.contains("name must be a non-empty string")));
        assert!(errors.iter().any(|e| e.contains("cases[0].shape")));
        assert!(errors.iter().any(|e| e.contains("duplicated")));
        assert!(errors.iter().any(|e| e.contains("assert at least one metric")));
        assert!(errors.iter().any(|e| e.contains("cases[2].shape")));
    }

    #[test]
    fn repair_fixes_common_authoring_mistakes() {
        let raw = json!({
            "cases": [
                {
                    "shape": { "kind": " Box ", "length": "10", "width": 10, "height": 10 },
                    "expect": { "volume": "1000", "bbox_min": ["0", 0, 0], "tolerance": 0 }
                },
                {
                    "name": "dup",
                    "shape": { "kind": "loft", "sections": [[[0,0,0],[1,0,0],[0,1,0]], [[0,0,5],[1,0,5],[0,1,5]]] },
                    "expect": { "faces": 4 }
                },
                { "name": "dup", "shape": { "kind": "sphere", "radius": 2 }, "expect": { "volume": 33.5 } }
            ]
        });
        let (repaired, repairs) = repair(&raw);
        assert_eq!(repaired["version"], 1);
        assert_eq!(repaired["name"], "GeoSpec");
        assert_eq!(repaired["cases"][0]["shape"]["kind"], "box");
        assert_eq!(repaired["cases"][0]["expect"]["volume"], 1000.0);
        assert_eq!(repaired["cases"][0]["expect"]["tolerance"], DEFAULT_TOLERANCE);
        assert_eq!(repaired["cases"][0]["expect"]["bbox_min"], json!([0.0, 0.0, 0.0]));
        assert_eq!(repaired["cases"][1]["shape"]["ruled"], false);
        assert_eq!(repaired["cases"][2]["name"], "dup-2");
        assert!(repairs.iter().any(|r| r.contains("duplicate case")));
        let (spec, _) = validate_and_repair(&raw).unwrap();
        assert_eq!(spec.cases.len(), 3);
        assert_eq!(spec.cases[0].name, "case-1");
        assert_eq!(spec.cases[2].name, "dup-2");
    }

    #[test]
    fn repair_cannot_save_an_invalid_shape() {
        let raw = json!({
            "version": 1,
            "name": "bad",
            "cases": [{ "name": "c", "shape": { "kind": "box", "length": 0, "width": 1, "height": 1 }, "expect": { "volume": 1 } }]
        });
        let errors = validate_and_repair(&raw).unwrap_err();
        assert!(errors.iter().any(|e| e.contains("cases[0].shape")));
    }

    #[test]
    fn compares_metrics_with_relative_tolerance() {
        let spec = validate(&box_case()).unwrap();
        let ok = Metrics { volume: 1000.0, area: 600.0, faces: 6, edges: 12, bbox_min: [0.0; 3], bbox_max: [10.0; 3] };
        assert!(compare(&spec.cases[0], &ok).is_empty());
        let bad = Metrics { volume: 1200.0, area: 600.0, faces: 5, edges: 12, bbox_min: [0.0; 3], bbox_max: [10.0, 10.0, 11.0] };
        let failures = compare(&spec.cases[0], &bad);
        assert_eq!(failures.len(), 3);
        assert!(failures[0].contains("volume: expected 1000, got 1200"));
        assert!(failures[1].contains("faces: expected 6, got 5"));
        assert!(failures[2].contains("bbox_max"));
    }
}
