//! Task graph model (AC-041): lanes, typed edges and status classes, with Mermaid output.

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
        let by_id: BTreeMap<&str, &GraphNode> =
            self.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
        let mut out = String::from("flowchart TD\n");
        for (index, lane) in self.lanes.iter().enumerate() {
            out.push_str(&format!(
                "  subgraph lane{index}[\"{}\"]\n",
                escape(&lane.label)
            ));
            for id in &lane.nodes {
                let node = by_id[id.as_str()];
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
                out.push_str(&format!("    {}[\"{label}\"]:::{}\n", node.id, node.status));
            }
            out.push_str("  end\n");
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

fn escape(text: &str) -> String {
    text.replace('"', "#quot;")
}
