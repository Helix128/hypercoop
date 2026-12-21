//! Task graph model (AC-041): lanes, typed edges and status classes, with Mermaid and
//! area tree (AC-073) output.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use serde::Serialize;

use crate::{
    contracts,
    specs::{Task, TaskClass, compute_waves},
    state::{self, TaskRecord},
};

/// Edge types selectable with `--edges`. `State` toggles the claim/QA overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    Depends,
    Files,
    Ac,
    State,
}

impl EdgeKind {
    pub const ALL: [EdgeKind; 4] = [Self::Depends, Self::Files, Self::Ac, Self::State];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Depends => "depends",
            Self::Files => "files",
            Self::Ac => "ac",
            Self::State => "state",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == value)
    }
}

/// Parse a comma-separated `--edges` value; unknown or empty entries are errors.
pub fn parse_edge_kinds(value: &str) -> Result<BTreeSet<EdgeKind>, String> {
    let mut kinds = BTreeSet::new();
    for part in value.split(',') {
        let part = part.trim();
        let kind = EdgeKind::parse(part).ok_or_else(|| {
            format!("unknown edge type '{part}' (expected depends, files, ac or state)")
        })?;
        kinds.insert(kind);
    }
    Ok(kinds)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GraphNode {
    pub id: String,
    /// `pending` or a task state (`in_progress`, `needs_fix`, `qa_passed`, `completed`,
    /// `escalated`, `merge_conflict`).
    pub status: String,
    pub class: TaskClass,
    pub milestone: Option<String>,
    pub description: String,
    pub wave: usize,
    pub boost: Option<u8>,
    pub owner: Option<String>,
    pub qa_attempts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GraphEdge {
    pub from: String,
    pub to: String,
    pub kind: EdgeKind,
    /// Shared `files:` entries or AC ids; `None` for `depends`.
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GraphLane {
    /// `milestone` or `class`.
    pub kind: String,
    pub label: String,
    pub first_wave: usize,
    pub nodes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TaskGraph {
    pub nodes: Vec<GraphNode>,
    pub lanes: Vec<GraphLane>,
    /// Every edge of every type (depends, files, ac), sorted; callers filter by `kind`.
    pub edges: Vec<GraphEdge>,
}

impl TaskGraph {
    /// Build the graph from parsed tasks and the claim/QA state records.
    pub fn build(tasks: &[Task], records: &BTreeMap<String, TaskRecord>) -> Result<Self, String> {
        let waves = compute_waves(tasks)
            .map_err(|cycle| format!("dependency cycle among: {}", cycle.join(", ")))?;
        let mut wave_of: BTreeMap<&str, usize> = BTreeMap::new();
        for (index, wave) in waves.iter().enumerate() {
            for task in wave {
                wave_of.entry(task.id.as_str()).or_insert(index);
            }
        }

        let mut by_id: BTreeMap<&str, &Task> = BTreeMap::new();
        for task in tasks {
            by_id.entry(task.id.as_str()).or_insert(task);
        }

        let mut nodes: Vec<GraphNode> = by_id
            .values()
            .map(|task| {
                let record = records.get(&task.id);
                let status = if task.completed {
                    "completed".to_owned()
                } else {
                    record.map_or("pending", |r| r.status.as_str()).to_owned()
                };
                GraphNode {
                    id: task.id.clone(),
                    status,
                    class: task.class,
                    milestone: task.milestone.clone(),
                    description: task.description.clone(),
                    wave: wave_of.get(task.id.as_str()).copied().unwrap_or(0),
                    boost: task.boost,
                    owner: record.and_then(|r| r.owner.clone()),
                    qa_attempts: record.map_or(0, |r| r.qa_reports.len() as u32),
                }
            })
            .collect();
        nodes.sort_by(|a, b| (a.wave, &a.id).cmp(&(b.wave, &b.id)));

        let mut lane_map: BTreeMap<(String, String), GraphLane> = BTreeMap::new();
        for node in &nodes {
            let (kind, label) = match &node.milestone {
                Some(m) => ("milestone", m.clone()),
                None => ("class", node.class.as_str().to_owned()),
            };
            let lane = lane_map
                .entry((kind.to_owned(), label.clone()))
                .or_insert_with(|| GraphLane {
                    kind: kind.to_owned(),
                    label,
                    first_wave: node.wave,
                    nodes: Vec::new(),
                });
            lane.first_wave = lane.first_wave.min(node.wave);
            lane.nodes.push(node.id.clone());
        }
        let mut lanes: Vec<GraphLane> = lane_map.into_values().collect();
        lanes.sort_by(|a, b| {
            (a.first_wave, &a.kind, &a.label).cmp(&(b.first_wave, &b.kind, &b.label))
        });

        let mut edges = Vec::new();
        let mut depends = BTreeSet::new();
        for task in by_id.values() {
            for dep in &task.dependencies {
                if by_id.contains_key(dep.as_str()) {
                    depends.insert((dep.clone(), task.id.clone()));
                }
            }
        }
        edges.extend(depends.into_iter().map(|(from, to)| GraphEdge {
            from,
            to,
            kind: EdgeKind::Depends,
            label: None,
        }));
        let ids: Vec<&str> = by_id.keys().copied().collect();
        for (i, a) in ids.iter().enumerate() {
            for b in &ids[i + 1..] {
                for (kind, left, right) in [
                    (EdgeKind::Files, &by_id[a].files, &by_id[b].files),
                    (EdgeKind::Ac, &by_id[a].acceptance, &by_id[b].acceptance),
                ] {
                    let left: BTreeSet<&String> = left.iter().collect();
                    let shared: Vec<&str> = right
                        .iter()
                        .filter(|entry| left.contains(entry))
                        .map(String::as_str)
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect();
                    if !shared.is_empty() {
                        edges.push(GraphEdge {
                            from: (*a).to_owned(),
                            to: (*b).to_owned(),
                            kind,
                            label: Some(shared.join(", ")),
                        });
                    }
                }
            }
        }
        edges.sort_by(|a, b| (a.kind, &a.from, &a.to).cmp(&(b.kind, &b.from, &b.to)));

        Ok(Self {
            nodes,
            lanes,
            edges,
        })
    }

    /// Load contracts and task state under `root` and build the graph.
    pub fn load(root: &Path) -> Result<Self, String> {
        let inspection = contracts::inspect_project(root);
        if inspection.absent {
            return Err("contracts are missing".to_owned());
        }
        if !inspection.errors.is_empty() {
            return Err(inspection
                .errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; "));
        }
        let records = state::load_all(root)?;
        Self::build(&inspection.tasks, &records)
    }

    /// The area tree from `milestone:` paths, and the tasks that have no area.
    fn areas(&self) -> (Vec<Area<'_>>, Vec<&GraphNode>) {
        let mut areas = Vec::new();
        let mut unassigned = Vec::new();
        for node in &self.nodes {
            let path: Vec<&str> = node
                .milestone
                .as_deref()
                .map(segments)
                .into_iter()
                .flatten()
                .collect();
            if path.is_empty() {
                unassigned.push(node);
            } else {
                Area::insert(&mut areas, &path, node);
            }
        }
        Area::sort(&mut areas);
        (areas, unassigned)
    }

    /// Render the area tree as text, `No area` last.
    pub fn to_tree(&self) -> String {
        let (mut areas, unassigned) = self.areas();
        if !unassigned.is_empty() {
            areas.push(Area {
                name: "No area".to_owned(),
                first_wave: 0,
                nodes: unassigned,
                children: Vec::new(),
            });
        }
        let all: Vec<&GraphNode> = self.nodes.iter().collect();
        let (done, total) = count(&all);
        let mut out = format!("Project {done}/{total}\n");
        for (i, area) in areas.iter().enumerate() {
            area.text("", i + 1 == areas.len(), &mut out);
        }
        out
    }

    /// Render Mermaid `flowchart TD`. `state` adds owner and QA attempts to node labels.
    pub fn to_mermaid(&self, kinds: &BTreeSet<EdgeKind>) -> String {
        const STATUSES: [(&str, &str); 7] = [
            ("pending", "fill:#eeeeee,stroke:#999999,color:#333333"),
            ("in_progress", "fill:#fff3bf,stroke:#f08c00,color:#333333"),
            ("needs_fix", "fill:#ffe3e3,stroke:#e03131,color:#333333"),
            ("qa_passed", "fill:#d0ebff,stroke:#1c7ed6,color:#333333"),
            ("completed", "fill:#d3f9d8,stroke:#2f9e44,color:#333333"),
            ("escalated", "fill:#ffc9c9,stroke:#c92a2a,color:#333333"),
            (
                "merge_conflict",
                "fill:#ffd8a8,stroke:#d9480f,color:#333333",
            ),
        ];
        let mut out = String::from("flowchart TD\n");
        let node_line = |node: &GraphNode, indent: &str| {
            let mut label = format!("{} w{}", node.id, node.wave);
            if let Some(boost) = node.boost {
                label.push_str(&format!(" boost {boost}"));
            }
            if kinds.contains(&EdgeKind::State) {
                if let Some(owner) = &node.owner {
                    label.push_str(&format!("<br/>{}", escape(owner)));
                }
                if node.qa_attempts > 0 {
                    label.push_str(&format!("<br/>qa {}", node.qa_attempts));
                }
            }
            format!("{indent}{}[\"{label}\"]:::{}\n", node.id, node.status)
        };
        // Contracts without paths keep the flat lane order (class before milestone within
        // a wave); with paths, areas follow the text tree order and class lanes come last.
        let paths = self
            .nodes
            .iter()
            .any(|n| n.milestone.as_ref().is_some_and(|m| m.contains('/')));
        let (areas, unassigned) = self.areas();
        let mut top: Vec<((bool, usize, bool, String), Area)> = areas
            .into_iter()
            .map(|area| ((false, area.first_wave, true, area.name.clone()), area))
            .collect();
        let mut classes: BTreeMap<&str, Vec<&GraphNode>> = BTreeMap::new();
        for node in unassigned {
            classes.entry(node.class.as_str()).or_default().push(node);
        }
        for (name, nodes) in classes {
            let area = Area {
                name: name.to_owned(),
                first_wave: nodes[0].wave,
                nodes,
                children: Vec::new(),
            };
            top.push(((paths, area.first_wave, false, area.name.clone()), area));
        }
        top.sort_by(|a, b| a.0.cmp(&b.0));
        let mut index = 0;
        for (_, area) in &top {
            area.mermaid(1, &mut index, &node_line, &mut out);
        }
        for edge in self.edges.iter().filter(|e| kinds.contains(&e.kind)) {
            match (&edge.kind, &edge.label) {
                (EdgeKind::Depends, _) => {
                    out.push_str(&format!("  {} --> {}\n", edge.from, edge.to));
                }
                (_, label) => {
                    let label = escape(label.as_deref().unwrap_or_default());
                    out.push_str(&format!("  {} -.->|\"{label}\"| {}\n", edge.from, edge.to));
                }
            }
        }
        for (status, style) in STATUSES {
            out.push_str(&format!("  classDef {status} {style}\n"));
        }
        out
    }
}

/// Segments of a `milestone:` path: split on `/`, trimmed, empty ones dropped.
fn segments(milestone: &str) -> impl Iterator<Item = &str> {
    milestone
        .split('/')
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// One branch of the area tree.
struct Area<'a> {
    name: String,
    first_wave: usize,
    /// Tasks placed directly on this branch, by wave then ID.
    nodes: Vec<&'a GraphNode>,
    children: Vec<Area<'a>>,
}

impl<'a> Area<'a> {
    fn insert(areas: &mut Vec<Self>, path: &[&str], node: &'a GraphNode) {
        let at = areas
            .iter()
            .position(|a| a.name == path[0])
            .unwrap_or_else(|| {
                areas.push(Area {
                    name: path[0].to_owned(),
                    first_wave: node.wave,
                    nodes: Vec::new(),
                    children: Vec::new(),
                });
                areas.len() - 1
            });
        let area = &mut areas[at];
        area.first_wave = area.first_wave.min(node.wave);
        match &path[1..] {
            [] => area.nodes.push(node),
            rest => Self::insert(&mut area.children, rest, node),
        }
    }

    /// Siblings go by first wave, then name.
    fn sort(areas: &mut [Self]) {
        areas.sort_by(|a, b| (a.first_wave, &a.name).cmp(&(b.first_wave, &b.name)));
        for area in areas {
            Self::sort(&mut area.children);
        }
    }

    /// `(completed, total)` tasks, sub-branches included.
    fn count(&self) -> (usize, usize) {
        self.children
            .iter()
            .map(Self::count)
            .fold(count(&self.nodes), |a, b| (a.0 + b.0, a.1 + b.1))
    }

    fn text(&self, prefix: &str, last: bool, out: &mut String) {
        let (done, total) = self.count();
        let (guide, pad) = guides(last);
        out.push_str(&format!("{prefix}{guide}{} {done}/{total}\n", self.name));
        let prefix = format!("{prefix}{pad}");
        let len = self.nodes.len() + self.children.len();
        for (i, node) in self.nodes.iter().enumerate() {
            let (guide, _) = guides(i + 1 == len);
            out.push_str(&format!(
                "{prefix}{guide}{} [{}] {}\n",
                node.id, node.status, node.description
            ));
        }
        for (i, child) in self.children.iter().enumerate() {
            child.text(&prefix, self.nodes.len() + i + 1 == len, out);
        }
    }

    fn mermaid(
        &self,
        depth: usize,
        index: &mut usize,
        node_line: &impl Fn(&GraphNode, &str) -> String,
        out: &mut String,
    ) {
        let indent = "  ".repeat(depth);
        out.push_str(&format!(
            "{indent}subgraph lane{index}[\"{}\"]\n",
            escape(&self.name)
        ));
        *index += 1;
        for node in &self.nodes {
            out.push_str(&node_line(node, &format!("{indent}  ")));
        }
        for child in &self.children {
            child.mermaid(depth + 1, index, node_line, out);
        }
        out.push_str(&format!("{indent}end\n"));
    }
}

fn count(nodes: &[&GraphNode]) -> (usize, usize) {
    let done = nodes.iter().filter(|n| n.status == "completed").count();
    (done, nodes.len())
}

fn guides(last: bool) -> (&'static str, &'static str) {
    if last {
        ("└── ", "    ")
    } else {
        ("├── ", "│   ")
    }
}

fn escape(text: &str) -> String {
    text.replace('"', "#quot;")
}
