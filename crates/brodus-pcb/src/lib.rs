use brodus_core::{CheckFinding, Point, Project, Trace, Via};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RatsnestAirwire {
    pub net: String,
    pub from: Point,
    pub to: Point,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutorouteReport {
    pub routed_nets: usize,
    pub unrouted_nets: usize,
    pub total_vias: usize,
    pub total_length_mm: f64,
}

fn pad_map_by_net(project: &Project) -> BTreeMap<String, Vec<Point>> {
    let netlist = project.build_netlist();
    let mut nets: BTreeMap<String, Vec<Point>> = BTreeMap::new();
    for c in &project.components {
        if c.dnp || !c.kind.is_physical() {
            continue;
        }
        for (pin, pt, _, _) in c.pad_positions() {
            let key = format!("{}:{pin}", c.id);
            if let Some(net) = netlist.pin_to_net.get(&key) {
                nets.entry(net.clone()).or_default().push(pt);
            }
        }
    }
    nets
}

fn points_connected_by_copper(project: &Project, net: &str, a: Point, b: Point) -> bool {
    let tol = 0.65;
    let mut nodes: Vec<Point> = vec![a, b];
    let mut edges: Vec<(usize, usize)> = Vec::new();

    for t in &project.traces {
        if t.net != net || t.points.len() < 2 {
            continue;
        }
        let base = nodes.len();
        for &pt in &t.points {
            nodes.push(pt);
        }
        for i in 0..(t.points.len() - 1) {
            edges.push((base + i, base + i + 1));
        }
    }
    for v in &project.vias {
        if v.net == net {
            nodes.push(Point::new(v.x, v.y));
        }
    }

    let n = nodes.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize {
        while p[x] != x {
            p[x] = p[p[x]];
            x = p[x];
        }
        x
    }
    fn unite(p: &mut [usize], a: usize, b: usize) {
        let ra = find(p, a);
        let rb = find(p, b);
        if ra != rb {
            p[rb] = ra;
        }
    }

    for (u, v) in edges {
        unite(&mut parent, u, v);
    }
    for i in 0..n {
        for j in (i + 1)..n {
            if nodes[i].dist(nodes[j]) <= tol {
                unite(&mut parent, i, j);
            }
        }
    }
    find(&mut parent, 0) == find(&mut parent, 1)
}

/// Computes unrouted ratsnest airwires using Prim's MST per net.
pub fn compute_ratsnest(project: &Project) -> Vec<RatsnestAirwire> {
    let mut airwires = Vec::new();
    for (net, pads) in pad_map_by_net(project) {
        if pads.len() < 2 {
            continue;
        }
        let mut visited = vec![false; pads.len()];
        visited[0] = true;
        for _ in 1..pads.len() {
            let mut best: Option<(usize, usize, f64)> = None;
            for i in 0..pads.len() {
                if !visited[i] {
                    continue;
                }
                for j in 0..pads.len() {
                    if visited[j] {
                        continue;
                    }
                    let d = pads[i].dist(pads[j]);
                    if best.map(|b| d < b.2).unwrap_or(true) {
                        best = Some((i, j, d));
                    }
                }
            }
            if let Some((u, v, _)) = best {
                visited[v] = true;
                if !points_connected_by_copper(project, &net, pads[u], pads[v]) {
                    airwires.push(RatsnestAirwire {
                        net: net.clone(),
                        from: pads[u],
                        to: pads[v],
                    });
                }
            }
        }
    }
    airwires
}

fn point_to_segment_dist(p: Point, a: Point, b: Point) -> f64 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len2 = dx * dx + dy * dy;
    if len2 < 1e-12 {
        return p.dist(a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
    let proj = Point::new(a.x + t * dx, a.y + t * dy);
    p.dist(proj)
}

fn orient(a: Point, b: Point, c: Point) -> f64 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

fn segments_intersect(a1: Point, a2: Point, b1: Point, b2: Point) -> bool {
    let o1 = orient(a1, a2, b1);
    let o2 = orient(a1, a2, b2);
    let o3 = orient(b1, b2, a1);
    let o4 = orient(b1, b2, a2);
    (o1 * o2 < 0.0) && (o3 * o4 < 0.0)
}

fn segment_to_segment_dist(a1: Point, a2: Point, b1: Point, b2: Point) -> f64 {
    if segments_intersect(a1, a2, b1, b2) {
        return 0.0;
    }
    point_to_segment_dist(a1, b1, b2)
        .min(point_to_segment_dist(a2, b1, b2))
        .min(point_to_segment_dist(b1, a1, a2))
        .min(point_to_segment_dist(b2, a1, a2))
}

/// Runs geometric PCB Design Rules Check (DRC).
pub fn run_drc(project: &Project) -> Vec<CheckFinding> {
    let mut findings = Vec::new();
    let net_rules: HashMap<&str, (Option<f64>, Option<f64>)> = project
        .rules
        .nets
        .iter()
        .map(|r| (r.name.as_str(), (r.min_width, r.clearance)))
        .collect();

    // 1. Track width, edge clearance, and keepouts
    for (idx, tr) in project.traces.iter().enumerate() {
        let req_width = net_rules
            .get(tr.net.as_str())
            .and_then(|r| r.0)
            .unwrap_or(project.min_width)
            .max(project.min_width);
        if tr.width + 1e-6 < req_width {
            findings.push(CheckFinding {
                severity: "error".into(),
                code: "DRC_TRACK_WIDTH".into(),
                message: format!(
                    "Trace #{idx} on net {} has width {:.3} mm < minimum {:.3} mm.",
                    tr.net, tr.width, req_width
                ),
            });
        }

        let half = tr.width * 0.5;
        for pt in &tr.points {
            if pt.x - half < project.clearance
                || pt.y - half < project.clearance
                || pt.x + half > project.width - project.clearance
                || pt.y + half > project.height - project.clearance
            {
                findings.push(CheckFinding {
                    severity: "error".into(),
                    code: "DRC_BOARD_EDGE".into(),
                    message: format!(
                        "Trace #{idx} on net {} violates board edge clearance at ({:.2}, {:.2}).",
                        tr.net, pt.x, pt.y
                    ),
                });
                break;
            }
            for ko in &project.rules.keepouts {
                if ko.layer.as_deref().map(|l| l == tr.layer).unwrap_or(true)
                    && pt.x >= ko.x
                    && pt.x <= ko.x + ko.width
                    && pt.y >= ko.y
                    && pt.y <= ko.y + ko.height
                {
                    findings.push(CheckFinding {
                        severity: "error".into(),
                        code: "DRC_KEEPOUT".into(),
                        message: format!(
                            "Trace #{idx} on net {} enters keepout zone on {}.",
                            tr.net, tr.layer
                        ),
                    });
                    break;
                }
            }
        }
    }

    // 2. Pad board-edge check
    for c in &project.components {
        if c.dnp || !c.kind.is_physical() {
            continue;
        }
        for (pin, pt, dia, _) in c.pad_positions() {
            let r = dia * 0.5;
            if pt.x - r < 0.0
                || pt.y - r < 0.0
                || pt.x + r > project.width
                || pt.y + r > project.height
            {
                findings.push(CheckFinding {
                    severity: "error".into(),
                    code: "DRC_PAD_OUT_OF_BOUNDS".into(),
                    message: format!(
                        "Pad {}:{} at ({:.2}, {:.2}) extends outside board outline.",
                        c.id, pin, pt.x, pt.y
                    ),
                });
            }
        }
    }

    // 3. Same-layer different-net trace clearance
    for i in 0..project.traces.len() {
        for j in (i + 1)..project.traces.len() {
            let ti = &project.traces[i];
            let tj = &project.traces[j];
            if ti.net == tj.net || ti.layer != tj.layer {
                continue;
            }
            let req_clr = project
                .clearance
                .max(net_rules.get(ti.net.as_str()).and_then(|r| r.1).unwrap_or(0.0))
                .max(net_rules.get(tj.net.as_str()).and_then(|r| r.1).unwrap_or(0.0));
            let min_center_dist = 0.5 * (ti.width + tj.width) + req_clr;
            let mut violated = false;
            for a in ti.points.windows(2) {
                for b in tj.points.windows(2) {
                    if segment_to_segment_dist(a[0], a[1], b[0], b[1]) + 1e-6 < min_center_dist {
                        violated = true;
                        break;
                    }
                }
                if violated {
                    break;
                }
            }
            if violated {
                findings.push(CheckFinding {
                    severity: "error".into(),
                    code: "DRC_CLEARANCE".into(),
                    message: format!(
                        "Clearance violation on {} between nets {} and {} (< {:.3} mm).",
                        ti.layer, ti.net, tj.net, req_clr
                    ),
                });
            }
        }
    }

    // 4. Unrouted ratsnest airwires
    for aw in compute_ratsnest(project) {
        findings.push(CheckFinding {
            severity: "warning".into(),
            code: "DRC_UNROUTED_NET".into(),
            message: format!(
                "Unrouted airwire on net {} from ({:.1}, {:.1}) to ({:.1}, {:.1}).",
                aw.net, aw.from.x, aw.from.y, aw.to.x, aw.to.y
            ),
        });
    }

    findings
}

#[derive(Copy, Clone, Eq, PartialEq)]
struct AStarNode {
    f_score: i32,
    g_score: i32,
    x: i32,
    y: i32,
    layer: usize,
}

impl Ord for AStarNode {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .f_score
            .cmp(&self.f_score)
            .then_with(|| other.g_score.cmp(&self.g_score))
    }
}

impl PartialOrd for AStarNode {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn simplify_polyline(pts: Vec<Point>) -> Vec<Point> {
    if pts.len() <= 2 {
        return pts;
    }
    let mut out = vec![pts[0]];
    for i in 1..(pts.len() - 1) {
        let prev = *out.last().unwrap();
        let curr = pts[i];
        let next = pts[i + 1];
        let cross = ((curr.x - prev.x) * (next.y - curr.y)
            - (curr.y - prev.y) * (next.x - curr.x))
            .abs();
        if cross > 1e-6 {
            out.push(curr);
        }
    }
    out.push(*pts.last().unwrap());
    out
}

/// Multi-layer 3D A* autorouter with automatic via insertion and clearance avoidance.
pub fn autoroute_project(project: &mut Project, grid_mm: f64) -> AutorouteReport {
    let step = grid_mm.clamp(0.5, 2.54);
    let cols = (project.width / step).floor() as i32;
    let rows = (project.height / step).floor() as i32;
    let layers = if project.layers.is_empty() {
        vec!["F.Cu".to_string(), "B.Cu".to_string()]
    } else {
        project.layers.clone()
    };
    let num_layers = layers.len();

    project.traces.clear();
    project.vias.clear();

    // Occupied cells per (x, y, layer) -> net name
    let mut occupied: HashMap<(i32, i32, usize), String> = HashMap::new();

    // Mark keepouts
    for ko in &project.rules.keepouts {
        let x0 = (ko.x / step).floor() as i32;
        let x1 = ((ko.x + ko.width) / step).ceil() as i32;
        let y0 = (ko.y / step).floor() as i32;
        let y1 = ((ko.y + ko.height) / step).ceil() as i32;
        for (l_idx, l_name) in layers.iter().enumerate() {
            if ko.layer.as_deref().map(|l| l == l_name).unwrap_or(true) {
                for gx in x0..=x1 {
                    for gy in y0..=y1 {
                        occupied.insert((gx, gy, l_idx), "__KEEPOUT__".into());
                    }
                }
            }
        }
    }

    // Mark component pads across all layers (through-hole)
    let net_pads = pad_map_by_net(project);
    for (net, pads) in &net_pads {
        for pt in pads {
            let gx = (pt.x / step).round() as i32;
            let gy = (pt.y / step).round() as i32;
            for l in 0..num_layers {
                occupied.insert((gx, gy, l), net.clone());
            }
        }
    }

    let airwires = compute_ratsnest(project);
    let mut routed_nets_set = HashSet::new();
    let mut unrouted_nets_set = HashSet::new();
    let mut total_length_mm = 0.0;

    for aw in airwires {
        let sx = (aw.from.x / step).round() as i32;
        let sy = (aw.from.y / step).round() as i32;
        let tx = (aw.to.x / step).round() as i32;
        let ty = (aw.to.y / step).round() as i32;

        let mut heap = BinaryHeap::new();
        let mut g_map: HashMap<(i32, i32, usize), i32> = HashMap::new();
        let mut came_from: HashMap<(i32, i32, usize), (i32, i32, usize)> = HashMap::new();

        let h0 = ((tx - sx).abs() + (ty - sy).abs()) * 10;
        heap.push(AStarNode {
            f_score: h0,
            g_score: 0,
            x: sx,
            y: sy,
            layer: 0,
        });
        g_map.insert((sx, sy, 0), 0);

        let mut goal: Option<(i32, i32, usize)> = None;
        let dirs = [(1, 0), (-1, 0), (0, 1), (0, -1)];

        while let Some(curr) = heap.pop() {
            let key = (curr.x, curr.y, curr.layer);
            if curr.x == tx && curr.y == ty {
                goal = Some(key);
                break;
            }
            if curr.g_score > *g_map.get(&key).unwrap_or(&i32::MAX) {
                continue;
            }

            // Planar moves
            for (dx, dy) in dirs {
                let nx = curr.x + dx;
                let ny = curr.y + dy;
                if nx <= 0 || ny <= 0 || nx >= cols || ny >= rows {
                    continue;
                }
                let nkey = (nx, ny, curr.layer);
                if let Some(owner) = occupied.get(&nkey) {
                    if owner != &aw.net {
                        continue;
                    }
                }
                let ng = curr.g_score + 10;
                if ng < *g_map.get(&nkey).unwrap_or(&i32::MAX) {
                    g_map.insert(nkey, ng);
                    came_from.insert(nkey, key);
                    let h = ((tx - nx).abs() + (ty - ny).abs()) * 10;
                    heap.push(AStarNode {
                        f_score: ng + h,
                        g_score: ng,
                        x: nx,
                        y: ny,
                        layer: curr.layer,
                    });
                }
            }

            // Via layer transition
            for nl in 0..num_layers {
                if nl == curr.layer {
                    continue;
                }
                let nkey = (curr.x, curr.y, nl);
                if let Some(owner) = occupied.get(&nkey) {
                    if owner != &aw.net {
                        continue;
                    }
                }
                let ng = curr.g_score + 35; // Via cost penalty
                if ng < *g_map.get(&nkey).unwrap_or(&i32::MAX) {
                    g_map.insert(nkey, ng);
                    came_from.insert(nkey, key);
                    let h = ((tx - curr.x).abs() + (ty - curr.y).abs()) * 10;
                    heap.push(AStarNode {
                        f_score: ng + h,
                        g_score: ng,
                        x: curr.x,
                        y: curr.y,
                        layer: nl,
                    });
                }
            }
        }

        if let Some(mut cur) = goal {
            let mut path = vec![cur];
            while let Some(&prev) = came_from.get(&cur) {
                path.push(prev);
                cur = prev;
            }
            path.reverse();

            for &cell in &path {
                occupied.insert(cell, aw.net.clone());
            }

            // Split into per-layer trace segments and vias
            let mut seg_layer = path[0].2;
            let mut seg_pts: Vec<Point> = vec![aw.from];

            for i in 1..path.len() {
                let (gx, gy, l) = path[i];
                let pt = if i == path.len() - 1 {
                    aw.to
                } else {
                    Point::new(gx as f64 * step, gy as f64 * step)
                };
                if l != seg_layer {
                    let via_pt = *seg_pts.last().unwrap();
                    if seg_pts.len() >= 2 {
                        let simp = simplify_polyline(seg_pts);
                        for w in simp.windows(2) {
                            total_length_mm += w[0].dist(w[1]);
                        }
                        project.traces.push(Trace {
                            net: aw.net.clone(),
                            layer: layers[seg_layer].clone(),
                            width: project.min_width.max(0.25),
                            points: simp,
                        });
                    }
                    project.vias.push(Via {
                        net: aw.net.clone(),
                        x: via_pt.x,
                        y: via_pt.y,
                        diameter: 0.8,
                        drill: 0.4,
                    });
                    seg_layer = l;
                    seg_pts = vec![via_pt, pt];
                } else {
                    seg_pts.push(pt);
                }
            }

            if seg_pts.len() >= 2 {
                let simp = simplify_polyline(seg_pts);
                for w in simp.windows(2) {
                    total_length_mm += w[0].dist(w[1]);
                }
                project.traces.push(Trace {
                    net: aw.net.clone(),
                    layer: layers[seg_layer].clone(),
                    width: project.min_width.max(0.25),
                    points: simp,
                });
            }

            routed_nets_set.insert(aw.net);
        } else {
            unrouted_nets_set.insert(aw.net);
        }
    }

    AutorouteReport {
        routed_nets: routed_nets_set.len(),
        unrouted_nets: unrouted_nets_set.len(),
        total_vias: project.vias.len(),
        total_length_mm,
    }
}

/// Exports a KiCad S-expression board file (.kicad_pcb).
pub fn export_kicad_pcb(project: &Project) -> String {
    let netlist = project.build_netlist();
    let mut net_ids: BTreeMap<String, usize> = BTreeMap::new();
    for (idx, net) in netlist.net_to_pins.keys().enumerate() {
        net_ids.insert(net.clone(), idx + 1);
    }

    let mut out = String::new();
    out.push_str("(kicad_pcb (version 20240108) (generator \"brodus-rust\")\n");
    out.push_str("  (net 0 \"\")\n");
    for (net, id) in &net_ids {
        out.push_str(&format!("  (net {id} \"{net}\")\n"));
    }

    // Board outline on Edge.Cuts
    let w = project.width;
    let h = project.height;
    out.push_str(&format!(
        "  (gr_rect (start 0 0) (end {w:.3} {h:.3}) (layer \"Edge.Cuts\") (width 0.15))\n"
    ));

    // Footprints
    for c in &project.components {
        if c.dnp || !c.kind.is_physical() {
            continue;
        }
        out.push_str(&format!(
            "  (footprint \"Brodus:{}\" (layer \"F.Cu\") (at {:.3} {:.3} {:.1})\n",
            c.kind.display_name().replace(' ', "_"),
            c.bx,
            c.by,
            c.board_angle
        ));
        out.push_str(&format!(
            "    (fp_text reference \"{}\" (at 0 -2.5) (layer \"F.SilkS\"))\n",
            c.id
        ));
        for (pin, pt, dia, drill) in c.pad_positions() {
            let net_name = netlist
                .pin_to_net
                .get(&format!("{}:{pin}", c.id))
                .cloned()
                .unwrap_or_default();
            let nid = net_ids.get(&net_name).copied().unwrap_or(0);
            out.push_str(&format!(
                "    (pad \"{pin}\" thru_hole circle (at {:.3} {:.3}) (size {dia:.2} {dia:.2}) (drill {drill:.2}) (layers *.Cu *.Mask) (net {nid} \"{net_name}\"))\n",
                pt.x - c.bx,
                pt.y - c.by
            ));
        }
        out.push_str("  )\n");
    }

    // Copper segments
    for tr in &project.traces {
        let nid = net_ids.get(&tr.net).copied().unwrap_or(0);
        for seg in tr.points.windows(2) {
            out.push_str(&format!(
                "  (segment (start {:.3} {:.3}) (end {:.3} {:.3}) (width {:.3}) (layer \"{}\") (net {nid}))\n",
                seg[0].x, seg[0].y, seg[1].x, seg[1].y, tr.width, tr.layer
            ));
        }
    }

    // Vias
    for v in &project.vias {
        let nid = net_ids.get(&v.net).copied().unwrap_or(0);
        out.push_str(&format!(
            "  (via (at {:.3} {:.3}) (size {:.2}) (drill {:.2}) (layers \"F.Cu\" \"B.Cu\") (net {nid}))\n",
            v.x, v.y, v.diameter, v.drill
        ));
    }

    out.push_str(")\n");
    out
}

/// Exports a standard RS-274X Gerber copper layer.
pub fn export_gerber_layer(project: &Project, layer: &str) -> String {
    let mut out = String::new();
    out.push_str("G04 Brodus Rust RS-274X Gerber Export*\n");
    out.push_str(&format!("G04 Layer: {layer}*\n"));
    out.push_str("%FSLAX34Y34*%\n%MOMM*%\n");
    out.push_str("%ADD10C,0.2500*%\n");
    out.push_str("%ADD11C,1.6000*%\n");
    out.push_str("%ADD12C,0.8000*%\n");

    let coord = |v: f64| -> i64 { (v * 10_000.0).round() as i64 };

    out.push_str("D10*\n");
    for tr in &project.traces {
        if tr.layer != layer {
            continue;
        }
        for (idx, pt) in tr.points.iter().enumerate() {
            let cmd = if idx == 0 { "D02" } else { "D01" };
            out.push_str(&format!("X{}Y{}{cmd}*\n", coord(pt.x), coord(pt.y)));
        }
    }

    out.push_str("D11*\n");
    for c in &project.components {
        if c.dnp || !c.kind.is_physical() {
            continue;
        }
        for (_, pt, _, _) in c.pad_positions() {
            out.push_str(&format!("X{}Y{}D03*\n", coord(pt.x), coord(pt.y)));
        }
    }

    out.push_str("D12*\n");
    for v in &project.vias {
        out.push_str(&format!("X{}Y{}D03*\n", coord(v.x), coord(v.y)));
    }

    out.push_str("M02*\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drc_catches_narrow_trace_and_unrouted_net() {
        let mut proj = Project::demo_rc_filter();
        proj.traces.push(Trace {
            net: "VOUT".into(),
            layer: "F.Cu".into(),
            width: 0.1, // below 0.25mm minimum
            points: vec![Point::new(10.0, 10.0), Point::new(15.0, 10.0)],
        });
        let findings = run_drc(&proj);
        assert!(findings.iter().any(|f| f.code == "DRC_TRACK_WIDTH"));
        assert!(findings.iter().any(|f| f.code == "DRC_UNROUTED_NET"));
    }

    #[test]
    fn autoroute_connects_demo_rc_filter_cleanly() {
        let mut proj = Project::demo_rc_filter();
        let report = autoroute_project(&mut proj, 1.0);
        assert!(report.routed_nets >= 1);
        assert_eq!(report.unrouted_nets, 0);
        assert!(!proj.traces.is_empty());
        let drc = run_drc(&proj);
        let errors: Vec<_> = drc.iter().filter(|f| f.severity == "error").collect();
        assert!(errors.is_empty(), "Unexpected DRC errors: {errors:?}");
    }

    #[test]
    fn kicad_and_gerber_exports_non_empty() {
        let mut proj = Project::demo_rc_filter();
        autoroute_project(&mut proj, 1.0);
        let kicad = export_kicad_pcb(&proj);
        assert!(kicad.contains("(kicad_pcb"));
        assert!(kicad.contains("(segment"));
        let gerber = export_gerber_layer(&proj, "F.Cu");
        assert!(gerber.contains("%FSLAX34Y34*%"));
        assert!(gerber.contains("M02*"));
    }
}
