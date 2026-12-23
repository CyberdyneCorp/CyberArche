//! Builds and describes `.excalidraw` scenes (native-excalidraw-canvas spec).
//!
//! The editor does not fill in missing element fields, so every element carries
//! all of them.

use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::f64::consts::PI;

const EXCALIFONT: u32 = 5;
const CENTER: (f64, f64) = (520.0, 380.0);
const BRANCH_RADIUS: f64 = 280.0;
const CHILD_RADIUS: f64 = BRANCH_RADIUS * 0.7;
const CHILD_SPACING: f64 = 60.0;

/// Fill and stroke of the branches, in turn.
const BRANCH_COLORS: [(&str, &str); 6] = [
    ("#e7f5ff", "#1971c2"),
    ("#fff9db", "#f08c00"),
    ("#ebfbee", "#2f9e44"),
    ("#fff0f6", "#e64980"),
    ("#f3f0ff", "#7048e8"),
    ("#fff4e6", "#e8590c"),
];

struct NodeStyle {
    width: f64,
    height: f64,
    font_size: u32,
    fill: &'static str,
    stroke: &'static str,
}

const CENTER_STYLE: NodeStyle = NodeStyle {
    width: 200.0,
    height: 68.0,
    font_size: 20,
    fill: "#e7f5ff",
    stroke: "#1971c2",
};

const CHILD_STYLE: NodeStyle = NodeStyle {
    width: 140.0,
    height: 44.0,
    font_size: 14,
    fill: "#f8f9fa",
    stroke: "#868e96",
};

/// A placed node: where its shape is in the element list, and its box.
#[derive(Clone, Copy)]
struct Node {
    index: usize,
    center: (f64, f64),
    half: (f64, f64),
}

impl Node {
    /// Where the line from the node's center to `target` crosses its border.
    fn edge_toward(&self, target: (f64, f64)) -> (f64, f64) {
        let (dx, dy) = (target.0 - self.center.0, target.1 - self.center.1);
        if dx == 0.0 && dy == 0.0 {
            return self.center;
        }
        // Division by zero gives infinity, which `min` ignores.
        let scale = (self.half.0 / dx.abs()).min(self.half.1 / dy.abs());
        (self.center.0 + dx * scale, self.center.1 + dy * scale)
    }
}

/// An element with every field, changed by `fields`. The seed is fixed so that
/// the same map always gives the same scene.
fn element(id: &str, sequence: usize, fields: Value) -> Value {
    let mut element = json!({
        "id": id, "x": 0.0, "y": 0.0, "width": 0.0, "height": 0.0, "angle": 0,
        "strokeColor": "#1e1e1e", "backgroundColor": "transparent", "fillStyle": "solid",
        "strokeWidth": 2, "strokeStyle": "solid", "roundness": null, "roughness": 1,
        "opacity": 100, "seed": sequence + 1, "version": 1, "versionNonce": sequence + 1,
        "index": null, "isDeleted": false, "groupIds": [], "frameId": null,
        "boundElements": null, "updated": 0, "link": null, "locked": false,
    });
    if let (Value::Object(all), Value::Object(fields)) = (&mut element, fields) {
        all.extend(fields);
    }
    element
}

#[derive(Default)]
struct Scene {
    elements: Vec<Value>,
    /// Nodes placed so far. Each gets the ids `n`, `t` and `a` plus its number.
    nodes: usize,
}

impl Scene {
    /// Adds a rounded box with a centered label, and an arrow from its parent.
    fn add(
        &mut self,
        parent: Option<Node>,
        center: (f64, f64),
        label: &str,
        style: &NodeStyle,
    ) -> Node {
        let number = self.nodes;
        self.nodes += 1;
        let node = Node {
            index: self.elements.len(),
            center,
            half: (style.width / 2.0, style.height / 2.0),
        };
        self.add_box(number, node, label, style);
        if let Some(parent) = parent {
            self.add_arrow(number, parent, node);
        }
        node
    }

    fn add_box(&mut self, number: usize, node: Node, label: &str, style: &NodeStyle) {
        let (id, text_id) = (format!("n{number}"), format!("t{number}"));
        let (x, y) = (node.center.0 - node.half.0, node.center.1 - node.half.1);
        self.elements.push(element(
            &id,
            number,
            json!({
                "type": "rectangle", "x": x, "y": y, "width": style.width, "height": style.height,
                "backgroundColor": style.fill, "strokeColor": style.stroke,
                "roundness": {"type": 3}, "boundElements": [{"id": text_id, "type": "text"}],
            }),
        ));
        let font_size = f64::from(style.font_size);
        let characters = label.chars().count().max(1) as f64;
        let text_width = (characters * font_size * 0.55).min(style.width - 12.0);
        let text_height = font_size * 1.25;
        self.elements.push(element(
            &text_id,
            number,
            json!({
                "type": "text", "x": x + (style.width - text_width) / 2.0,
                "y": y + (style.height - text_height) / 2.0, "width": text_width,
                "height": text_height, "strokeColor": style.stroke, "text": label,
                "originalText": label, "fontSize": style.font_size, "fontFamily": EXCALIFONT,
                "textAlign": "center", "verticalAlign": "middle", "containerId": id,
                "autoResize": true, "lineHeight": 1.25,
            }),
        ));
    }

    fn add_arrow(&mut self, number: usize, source: Node, target: Node) {
        let id = format!("a{number}");
        let (start_x, start_y) = source.edge_toward(target.center);
        let (end_x, end_y) = target.edge_toward(source.center);
        let (dx, dy) = (end_x - start_x, end_y - start_y);
        for node in [source, target] {
            if let Some(bound) = self.elements[node.index]["boundElements"].as_array_mut() {
                bound.push(json!({"id": id, "type": "arrow"}));
            }
        }
        let binding = |node: Node| {
            let shape = &self.elements[node.index]["id"];
            json!({"elementId": shape, "focus": 0, "gap": 4})
        };
        let arrow = element(
            &id,
            number,
            json!({
                "type": "arrow", "x": start_x, "y": start_y, "width": dx.abs(),
                "height": dy.abs(), "strokeColor": "#495057", "points": [[0.0, 0.0], [dx, dy]],
                "startBinding": binding(source), "endBinding": binding(target),
                "startArrowhead": null, "endArrowhead": "arrow", "elbowed": false,
            }),
        );
        self.elements.push(arrow);
    }
}

/// One main branch of a mind map with its sub-items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    pub label: String,
    pub children: Vec<String>,
}

fn label_or(label: &str, default: &str, position: usize) -> String {
    match label.trim() {
        "" => format!("{default} {}", position + 1),
        label => label.to_owned(),
    }
}

/// A radial mind map: a central topic, branches around it, and their sub-items.
pub fn build_mindmap(central: &str, branches: &[Branch]) -> Value {
    let mut scene = Scene::default();
    let center = scene.add(None, CENTER, central.trim(), &CENTER_STYLE);
    for (i, branch) in branches.iter().enumerate() {
        let angle = -PI / 2.0 + (2.0 * PI * i as f64) / branches.len() as f64;
        let (x, y) = (
            CENTER.0 + BRANCH_RADIUS * angle.cos(),
            CENTER.1 + BRANCH_RADIUS * angle.sin(),
        );
        let (fill, stroke) = BRANCH_COLORS[i % BRANCH_COLORS.len()];
        let style = NodeStyle {
            width: 160.0,
            height: 52.0,
            font_size: 16,
            fill,
            stroke,
        };
        let label = label_or(&branch.label, "Branch", i);
        let node = scene.add(Some(center), (x, y), &label, &style);
        let middle = (branch.children.len() as f64 - 1.0) / 2.0;
        for (j, child) in branch.children.iter().enumerate() {
            let position = (
                x + CHILD_RADIUS * angle.cos(),
                y + CHILD_RADIUS * angle.sin() + (j as f64 - middle) * CHILD_SPACING,
            );
            let label = label_or(child, "Item", j);
            scene.add(Some(node), position, &label, &CHILD_STYLE);
        }
    }
    json!({
        "type": "excalidraw", "version": 2, "source": "cyberarche-agent",
        "elements": scene.elements, "appState": {}, "files": {},
    })
}

/// Shape labels and connections of a scene, given as JSON text or as an object.
/// Scenes drawn by users may be incomplete.
pub fn describe_scene(scene: &Value) -> String {
    let parsed;
    let scene = match scene {
        Value::String(text) if text.trim().is_empty() => return "(empty canvas)".to_owned(),
        Value::String(text) => match serde_json::from_str(text) {
            Ok(value) => {
                parsed = value;
                &parsed
            }
            Err(_) => return "(unreadable canvas)".to_owned(),
        },
        other => other,
    };
    let elements: Vec<&Map<String, Value>> = scene
        .get("elements")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .filter(|element| element.get("isDeleted") != Some(&Value::Bool(true)))
        .collect();
    if elements.is_empty() {
        return "(empty canvas)".to_owned();
    }
    describe_elements(&elements)
}

fn describe_elements(elements: &[&Map<String, Value>]) -> String {
    let labels = Labels::collect(elements);
    let mut shapes: Vec<&str> = of_kind(elements, &["rectangle", "ellipse", "diamond"])
        .map(|shape| {
            labels
                .of_shape(text_field(shape, "id"))
                .unwrap_or("(unlabelled)")
        })
        .collect();
    shapes.extend(&labels.free);
    let connections: Vec<String> = of_kind(elements, &["arrow"])
        .filter_map(|arrow| labels.connection(arrow))
        .collect();

    let mut parts = Vec::new();
    if !shapes.is_empty() {
        parts.push(format!("shapes: {}", shapes.join(", ")));
    }
    if !connections.is_empty() {
        parts.push(format!("connections: {}", connections.join("; ")));
    }
    if parts.is_empty() {
        return "(canvas with unlabelled elements)".to_owned();
    }
    parts.join(" | ")
}

fn text_field<'a>(element: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    let text = element.get(key)?.as_str()?;
    (!text.is_empty()).then_some(text)
}

fn of_kind<'a>(
    elements: &'a [&'a Map<String, Value>],
    kinds: &'a [&str],
) -> impl Iterator<Item = &'a Map<String, Value>> {
    elements
        .iter()
        .copied()
        .filter(|element| text_field(element, "type").is_some_and(|kind| kinds.contains(&kind)))
}

/// The texts of a scene: a shape's label names the shape as its container.
struct Labels<'a> {
    by_shape: HashMap<&'a str, &'a str>,
    free: Vec<&'a str>,
}

impl<'a> Labels<'a> {
    fn collect(elements: &'a [&'a Map<String, Value>]) -> Self {
        let mut labels = Self {
            by_shape: HashMap::new(),
            free: Vec::new(),
        };
        for element in of_kind(elements, &["text"]) {
            let text = text_field(element, "text").unwrap_or_default().trim();
            if text.is_empty() {
                continue;
            }
            match text_field(element, "containerId") {
                Some(shape) => {
                    labels.by_shape.insert(shape, text);
                }
                None => labels.free.push(text),
            }
        }
        labels
    }

    fn of_shape(&self, id: Option<&str>) -> Option<&'a str> {
        self.by_shape.get(id?).copied()
    }

    fn connection(&self, arrow: &Map<String, Value>) -> Option<String> {
        let end = |binding: &str| arrow.get(binding)?.get("elementId")?.as_str();
        let (start, end) = (end("startBinding"), end("endBinding"));
        if start.is_none() && end.is_none() {
            return None;
        }
        let name = |id: Option<&str>| {
            let label = self.of_shape(id).or(id).unwrap_or("?");
            label.to_owned()
        };
        Some(format!("{} → {}", name(start), name(end)))
    }
}
